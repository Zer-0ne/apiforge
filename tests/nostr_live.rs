use apiforge::nostr::*;
use std::time::Duration;

#[test]
#[ignore]
fn live_public_relay_publish_and_fetch() {
    let id_file =
        std::env::temp_dir().join(format!("apiforge-qa-nostr-{}.json", std::process::id()));
    let keys = load_or_create_identity(&id_file).unwrap();
    let ev = sign_event(
        &keys,
        WORKSPACE_KIND,
        vec![
            vec!["d".into(), "apiforge:qa-live-test".into()],
            vec!["t".into(), "apiforge".into()],
        ],
        r#"{"format":"apiforge-workspace-bundle","version":1,"qa":"nostr live test"}"#.into(),
    )
    .unwrap();
    println!("pubkey={} event={}", keys.pubkey_hex, ev.id);
    let relays = default_relays();
    let timeout = Duration::from_secs(8);
    let results = publish_event(&relays, &ev, timeout);
    let mut accepted: Vec<String> = Vec::new();
    for (url, res) in &results {
        println!("publish {url} -> {res:?}");
        if res.is_ok() {
            accepted.push(url.clone());
        }
    }
    assert!(!accepted.is_empty(), "no relay accepted the event");
    let fetched = fetch_event(&accepted, &ev.id, timeout).unwrap();
    println!("fetched content={}", fetched.content);
    assert_eq!(fetched.id, ev.id);
    verify_event(&fetched).unwrap();
    let link = build_share_link(&accepted, &ev.id);
    println!("share link: {link}");
    let _ = std::fs::remove_file(&id_file);
}
