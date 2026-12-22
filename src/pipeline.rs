//! Runs one request end-to-end: pre-request scripts → prepare → send → post-response scripts.

use crate::auth;
use crate::http::{self, HttpResponse, PreparedRequest};
use crate::model::*;
use crate::scripts::{self, ScriptInfo, ScriptRequestInfo, ScriptResponseInfo, TestResult};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct RunInput {
    pub spec: RequestSpec,
    /// Effective auth (inheritance already resolved by the caller).
    pub auth: Auth,
    pub pre_scripts: Vec<String>,
    pub post_scripts: Vec<String>,
    /// Variable scopes: env + collection + globals (+ data/local for runner iterations).
    pub bag: VarBag,
    pub info: ScriptInfo,
    pub settings: Settings,
    pub cookies: Vec<Cookie>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VarUpdates {
    pub environment: Option<BTreeMap<String, String>>,
    pub collection: Option<BTreeMap<String, String>>,
    pub globals: Option<BTreeMap<String, String>>,
}

impl VarUpdates {
    pub fn any(&self) -> bool {
        self.environment.is_some() || self.collection.is_some() || self.globals.is_some()
    }
}

#[derive(Clone, Debug)]
pub struct RunOutput {
    pub response: Result<HttpResponse, String>,
    pub prepared: Option<PreparedRequest>,
    pub tests: Vec<TestResult>,
    pub logs: Vec<String>,
    pub script_error: Option<String>,
    pub bag: VarBag,
    pub var_updates: VarUpdates,
    pub set_cookies: Vec<(String, String)>,
    pub cookie_url: String,
}

fn resolved_request_info(spec: &RequestSpec, bag: &VarBag) -> ScriptRequestInfo {
    let url = spec.normalized_url(&bag.resolve(&spec.url));
    let headers = active_kv(&spec.headers)
        .into_iter()
        .map(|(k, v)| (bag.resolve(k), bag.resolve(v)))
        .collect();
    ScriptRequestInfo {
        method: spec.method.as_str().to_string(),
        url,
        headers,
        body: bag.resolve(&spec.body.preview_text()),
    }
}

fn compute_updates(before: &VarBag, after: &VarBag) -> VarUpdates {
    VarUpdates {
        environment: if before.environment != after.environment {
            Some(after.environment.clone())
        } else {
            None
        },
        collection: if before.collection != after.collection {
            Some(after.collection.clone())
        } else {
            None
        },
        globals: if before.globals != after.globals {
            Some(after.globals.clone())
        } else {
            None
        },
    }
}

/// Execute a request with scripts, auth, cookies and variable updates.
pub fn run(input: &RunInput) -> RunOutput {
    let mut bag = input.bag.clone();
    bag.local.clear();
    let mut all_tests: Vec<TestResult> = Vec::new();
    let mut all_logs: Vec<String> = Vec::new();
    let mut script_error: Option<String> = None;

    // ---- pre-request scripts (request scripts + enabled plugin scripts) ----
    let mut spec = input.spec.clone();
    let mut pre_scripts = input.pre_scripts.clone();
    pre_scripts.extend(crate::plugins::scripts_for(
        &input.settings,
        crate::plugins::PluginStage::Request,
    ));
    if !pre_scripts.is_empty() {
        let req_info = resolved_request_info(&spec, &bag);
        let out = scripts::run(scripts::ScriptInput {
            scripts: &pre_scripts,
            bag: &bag,
            request: &req_info,
            response: None,
            info: &input.info,
            settings: &input.settings,
        });
        all_tests.extend(out.tests.clone());
        all_logs.extend(out.logs.clone());
        bag = out.bag.clone();
        if let Some(err) = &out.error {
            script_error = Some(format!("Pre-request script error: {err}"));
            return finish(
                input,
                bag,
                all_tests,
                all_logs,
                script_error,
                Err(format!("Pre-request script error: {err}")),
                None,
                Vec::new(),
                String::new(),
            );
        }
        // Header changes made through pm.request.headers.* are applied to the spec.
        let mut rows: Vec<Kv> = out
            .request_headers
            .iter()
            .map(|(k, v)| Kv::new(k, v))
            .collect();
        rows.push(Kv::blank());
        spec.headers = rows;
    }

    // ---- prepare -----------------------------------------------------------
    let resolved_url = spec.normalized_url(&bag.resolve(&spec.url));
    let cookie_header = cookie_header_from(&input.cookies, &resolved_url);
    // OAuth2 auto-refresh: refresh the access token shortly before expiry.
    let mut eff_auth = input.auth.clone();
    match auth::auto_refresh_oauth2(&mut eff_auth, &bag, &input.settings) {
        Ok(true) => all_logs.push("OAuth2 access token refreshed automatically".into()),
        Ok(false) => {}
        Err(e) => all_logs.push(format!("OAuth2 auto-refresh failed: {e}")),
    }
    let prepared = match http::prepare(
        &spec,
        &eff_auth,
        &bag,
        cookie_header.as_deref(),
        &input.settings,
    ) {
        Ok(p) => p,
        Err(e) => {
            return finish(
                input,
                bag,
                all_tests,
                all_logs,
                script_error,
                Err(e),
                None,
                Vec::new(),
                resolved_url,
            );
        }
    };

    // ---- send ----------------------------------------------------------------
    let response = http::send(&prepared, &input.settings);

    // ---- post-response scripts / tests ----------------------------------------
    let mut set_cookies: Vec<(String, String)> = Vec::new();
    let mut cookie_url = prepared.url.clone();
    if let Ok(resp) = &response {
        set_cookies = resp.set_cookie_headers();
        cookie_url = resp.final_url.clone();
        let mut post_scripts = input.post_scripts.clone();
        post_scripts.extend(crate::plugins::scripts_for(
            &input.settings,
            crate::plugins::PluginStage::Response,
        ));
        if !post_scripts.is_empty() && script_error.is_none() {
            let resp_info = ScriptResponseInfo {
                code: resp.status,
                status: resp.status_text.clone(),
                response_time: resp.duration_ms,
                size: resp.size,
                headers: resp.headers.clone(),
                body: resp.body_text(),
            };
            let req_info = ScriptRequestInfo {
                method: prepared.method.clone(),
                url: prepared.url.clone(),
                headers: prepared.headers.clone(),
                body: prepared.body_preview.clone(),
            };
            let out = scripts::run(scripts::ScriptInput {
                scripts: &post_scripts,
                bag: &bag,
                request: &req_info,
                response: Some(&resp_info),
                info: &input.info,
                settings: &input.settings,
            });
            all_tests.extend(out.tests.clone());
            all_logs.extend(out.logs.clone());
            bag = out.bag.clone();
            if let Some(err) = &out.error {
                script_error = Some(format!("Post-response script error: {err}"));
            }
        }
    }

    let var_updates = compute_updates(&input.bag, &bag);
    RunOutput {
        response,
        prepared: Some(prepared),
        tests: all_tests,
        logs: all_logs,
        script_error,
        bag,
        var_updates,
        set_cookies,
        cookie_url,
    }
}

#[allow(clippy::too_many_arguments)]
fn finish(
    input: &RunInput,
    bag: VarBag,
    tests: Vec<TestResult>,
    logs: Vec<String>,
    script_error: Option<String>,
    response: Result<HttpResponse, String>,
    prepared: Option<PreparedRequest>,
    set_cookies: Vec<(String, String)>,
    cookie_url: String,
) -> RunOutput {
    RunOutput {
        response,
        prepared,
        tests,
        logs,
        script_error,
        var_updates: compute_updates(&input.bag, &bag),
        bag,
        set_cookies,
        cookie_url,
    }
}
