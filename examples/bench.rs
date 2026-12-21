//! ApiForge micro-benchmarks (library layer + local HTTP throughput vs curl).
//! Run: cargo run --release --example bench

use apiforge::auth::{self, HawkConfig};
use apiforge::http::{self, PreparedRequest};
use apiforge::import_export;
use apiforge::jsonfmt;
use apiforge::model::*;
use apiforge::mqtt;
use apiforge::nostr;
use apiforge::soap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn synthetic_json(objects: usize) -> String {
    let mut s = String::with_capacity(objects * 130);
    s.push('[');
    for i in 0..objects {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "{{\"id\":{i},\"name\":\"item-{i}\",\"tags\":[\"alpha\",\"beta\"],\"active\":true,\"score\":{}.5,\"nested\":{{\"a\":1,\"b\":[1,2,3]}}}}",
            i % 100
        ));
    }
    s.push(']');
    s
}

fn collect_requests(col: &mut Collection, n: usize) {
    let mut folder = Folder::new("Generated");
    for i in 0..n {
        let spec = RequestSpec {
            name: format!("Request {i}"),
            method: if i % 3 == 0 {
                Method::POST
            } else {
                Method::GET
            },
            url: format!("https://api.example.com/v1/items/{{{{id}}}}?page={i}"),
            params: vec![Kv::new("limit", "50"), Kv::new("sort", "name")],
            path_vars: vec![Kv::new("id", &i.to_string())],
            headers: vec![
                Kv::new("Accept", "application/json"),
                Kv::new("X-Trace", "bench"),
            ],
            body: if i % 3 == 0 {
                Body::Raw {
                    lang: RawLang::Json,
                    text: "{\"name\":\"widget\",\"qty\":3}".into(),
                }
            } else {
                Body::None
            },
            ..RequestSpec::default()
        };
        folder.items.push(Node::Request(SavedRequest::new(spec)));
    }
    col.items.push(Node::Folder(folder));
}

fn bench_local_http() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = stop.clone();
    let body = r#"{"ok":true,"items":[1,2,3],"message":"hello benchmark"}"#;
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let server = std::thread::spawn(move || {
        listener.set_nonblocking(true).ok();
        while !stop_srv.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut sock, _)) => {
                    sock.set_read_timeout(Some(Duration::from_millis(500))).ok();
                    let mut buf = [0u8; 2048];
                    let _ = sock.read(&mut buf);
                    let _ = sock.write_all(response.as_bytes());
                    let _ = sock.flush();
                }
                Err(_) => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    });

    let url = format!("http://{addr}/items");
    let spec = RequestSpec {
        name: "bench".into(),
        method: Method::GET,
        url: url.clone(),
        ..RequestSpec::default()
    };
    let settings = Settings::default();
    let bag = VarBag::default();
    let prepared = http::prepare(&spec, &Auth::None, &bag, None, &settings).unwrap();

    // Warm-up + measure 250 sequential requests via http::send (fresh client per request, like the app).
    let n = 250;
    let mut latencies: Vec<f64> = Vec::with_capacity(n);
    let total = Instant::now();
    for _ in 0..n {
        let t = Instant::now();
        let resp = http::send(&prepared, &settings).expect("local request failed");
        if resp.status != 200 {
            eprintln!("unexpected status {}", resp.status);
        }
        latencies.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let total_ms = total.elapsed().as_secs_f64() * 1000.0;
    latencies.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let avg = latencies.iter().sum::<f64>() / n as f64;
    let p50 = latencies[n / 2];
    let p95 = latencies[(n as f64 * 0.95) as usize];
    println!(
        "HTTP localhost   {n} req   {total_ms:.0} ms total · {:.0} req/s · avg {avg:.2} ms · p50 {p50:.2} ms · p95 {p95:.2} ms (in-process, fresh client/req)",
        n as f64 / (total_ms / 1000.0)
    );

    // curl CLI comparison (process spawn per request).
    if let Ok(curl) = std::process::Command::new("curl").arg("--version").output() {
        if curl.status.success() {
            let m = 30;
            let mut slice: Vec<f64> = Vec::with_capacity(m);
            for _ in 0..m {
                let t = Instant::now();
                let out = std::process::Command::new("curl")
                    .args(["-s", "-o", "/dev/null", "--max-time", "5", &url])
                    .output();
                if out.map(|o| o.status.success()).unwrap_or(false) {
                    slice.push(t.elapsed().as_secs_f64() * 1000.0);
                }
            }
            if !slice.is_empty() {
                slice.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let avg = slice.iter().sum::<f64>() / slice.len() as f64;
                println!(
                    "curl CLI         {} req   avg {avg:.2} ms · median {:.2} ms (new process per request incl. startup)",
                    slice.len(),
                    slice[slice.len() / 2]
                );
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    let _ = server.join();
}

fn main() {
    println!("== ApiForge micro-benchmarks ==");

    // JSON pretty-print
    let json_text = synthetic_json(40_000);
    let mb = json_text.len() as f64 / (1024.0 * 1024.0);
    let t = Instant::now();
    let pretty = jsonfmt::pretty_json(&json_text).expect("valid json");
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "JSON pretty      {:.2} MB   {ms:.0} ms · {:.1} MB/s ({} out chars)",
        mb,
        mb / (ms / 1000.0),
        pretty.len()
    );

    // OpenAPI export
    let mut col = Collection::new("Bench API");
    collect_requests(&mut col, 300);
    let t = Instant::now();
    let mut size = 0usize;
    for _ in 0..20 {
        size = import_export::export_openapi_collection(&col).len();
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / 20.0;
    println!("OpenAPI export   300 req   {ms:.1} ms/export ({size} bytes)");

    // Request preparation (URL parse, auth apply, header merge)
    let spec = RequestSpec {
        name: "prep".into(),
        method: Method::POST,
        url: "https://api.example.com/v1/items/{{id}}?page=2".into(),
        params: vec![Kv::new("limit", "50"), Kv::new("sort", "name")],
        path_vars: vec![Kv::new("id", "42")],
        headers: vec![Kv::new("Accept", "application/json")],
        body: Body::Raw {
            lang: RawLang::Json,
            text: "{\"name\":\"widget\"}".into(),
        },
        ..RequestSpec::default()
    };
    let bag = VarBag::default();
    let settings = Settings::default();
    let n = 2000;
    let t = Instant::now();
    for _ in 0..n {
        let _ = http::prepare(&spec, &Auth::None, &bag, None, &settings).unwrap();
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "Prepare request   {n} ops    {ms:.1} ms · {:.0} k ops/s",
        n as f64 / ms
    );

    // Auth crypto: Hawk signing + MD4 + NTLMv2 Type 3
    let hawk = HawkConfig {
        auth_id: "bench-id".into(),
        auth_key: "bench-secret-key-value".into(),
        ext: "bench-ext".into(),
        include_hash: true,
    };
    let n = 50_000;
    let t = Instant::now();
    for _ in 0..n {
        let _ = auth::hawk_authorization(
            &hawk,
            "POST",
            "https://api.example.com/v1/x?a=1",
            b"{\"a\":1}",
        )
        .unwrap();
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "Hawk header       {n} ops   {ms:.0} ms · {:.0} k ops/s",
        n as f64 / ms
    );

    let n = 100_000;
    let t = Instant::now();
    for _ in 0..n {
        let _ = auth::md4(b"Password");
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "MD4 (NT hash)     {n} ops   {ms:.0} ms · {:.0} k ops/s",
        n as f64 / ms
    );

    // Minimal NTLM Type 2 challenge
    let mut t2 = b"NTLMSSP\0".to_vec();
    t2.extend_from_slice(&2u32.to_le_bytes());
    t2.extend_from_slice(&[0u8; 8]);
    t2.extend_from_slice(&0xE288_8235u32.to_le_bytes());
    t2.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    t2.extend_from_slice(&[0u8; 8]);
    let ti = b"\x02\x00\x0c\x00example.test\x00\x00";
    t2.extend_from_slice(&(ti.len() as u16).to_le_bytes());
    t2.extend_from_slice(&(ti.len() as u16).to_le_bytes());
    t2.extend_from_slice(&48u32.to_le_bytes());
    t2.extend_from_slice(ti);
    let n = 2_000;
    let t = Instant::now();
    for _ in 0..n {
        let _ = auth::ntlm_type3_message("alice", "Password", "CORP", &t2).unwrap();
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "NTLMv2 Type 3     {n} ops    {ms:.1} ms · {:.0} ops/s",
        n as f64 * 1000.0 / ms
    );

    // Nostr event signing / verification (BIP-340 Schnorr)
    let keys = nostr::generate_keys().unwrap();
    let n = 500;
    let t = Instant::now();
    let mut events = Vec::with_capacity(n);
    for i in 0..n {
        events.push(
            nostr::sign_event(
                &keys,
                nostr::WORKSPACE_KIND,
                vec![],
                format!("{{\"i\":{i}}}"),
            )
            .unwrap(),
        );
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "Nostr sign        {n} ops    {ms:.1} ms · {:.0} ops/s",
        n as f64 * 1000.0 / ms
    );
    let t = Instant::now();
    for ev in &events {
        nostr::verify_event(ev).unwrap();
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "Nostr verify      {n} ops    {ms:.1} ms · {:.0} ops/s",
        n as f64 * 1000.0 / ms
    );

    // MQTT packet parsing: 3000 QoS-0 PUBLISH packets in one buffer
    let mut stream: Vec<u8> = Vec::new();
    let n_pkts = 3000usize;
    for i in 0..n_pkts {
        let payload = format!("{{\"n\":{i},\"msg\":\"hello mqtt benchmark payload\"}}");
        let topic = "bench/topic";
        let mut body = Vec::new();
        body.extend_from_slice(&(topic.len() as u16).to_be_bytes());
        body.extend_from_slice(topic.as_bytes());
        body.extend_from_slice(payload.as_bytes());
        stream.push(0x30);
        let mut len = body.len();
        loop {
            let mut b = (len % 128) as u8;
            len /= 128;
            if len > 0 {
                b |= 0x80;
            }
            stream.push(b);
            if len == 0 {
                break;
            }
        }
        stream.extend_from_slice(&body);
    }
    let t = Instant::now();
    let (events, _acks) = mqtt::parse_packets(&mut stream.clone());
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(events.len(), n_pkts);
    println!(
        "MQTT parse        {n_pkts} pkts   {ms:.2} ms · {:.0} k pkts/s",
        n_pkts as f64 / ms
    );

    // WSDL parsing
    let wsdl = r#"<?xml version="1.0"?><definitions xmlns="http://schemas.xmlsoap.org/wsdl/" xmlns:soap="http://schemas.xmlsoap.org/wsdl/soap/" xmlns:tns="http://tempuri.org/" targetNamespace="http://tempuri.org/"><portType name="Calc"><operation name="Add"><input message="tns:AddSoapIn"/></operation><operation name="Sub"><input message="tns:SubSoapIn"/></operation></portType><binding name="Calc" type="tns:Calc"><soap:binding transport="http://schemas.xmlsoap.org/soap/http"/><operation name="Add"><soap:operation soapAction="http://tempuri.org/Add"/></operation><operation name="Sub"><soap:operation soapAction="http://tempuri.org/Sub"/></operation></binding><service name="Calc"><port name="Calc" binding="tns:Calc"><soap:address location="http://example.com/calc.asmx"/></port></service></definitions>"#;
    let n = 500;
    let t = Instant::now();
    for _ in 0..n {
        let svc = soap::parse_wsdl(wsdl).unwrap();
        assert_eq!(svc.operations.len(), 2);
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "WSDL parse        {n} ops    {ms:.1} ms · {:.0} k ops/s",
        n as f64 / ms
    );

    bench_local_http();
    let _ = std::mem::size_of::<PreparedRequest>();
}
