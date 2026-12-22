//! Postman-style JavaScript scripts (pre-request / post-response tests) on Boa.
//!
//! The JS surface mimics Postman's `pm.*` API with a small built-in `expect`
//! assertion library. All native hooks go through a thread-local host.

use crate::model::{Settings, VarBag};
use boa_engine::{native_function::NativeFunction, string::JsString, Context, JsValue, Source};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TestResult {
    pub name: String,
    pub passed: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ScriptRequestInfo {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

#[derive(Clone, Debug, Default)]
pub struct ScriptResponseInfo {
    pub code: u16,
    pub status: String,
    pub response_time: u64,
    pub size: usize,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

#[derive(Clone, Debug, Default)]
pub struct ScriptInfo {
    pub request_name: String,
    pub event: String,
    pub iteration: u32,
    pub iteration_count: u32,
}

#[derive(Clone, Debug)]
pub struct ScriptInput<'a> {
    pub scripts: &'a [String],
    pub bag: &'a VarBag,
    pub request: &'a ScriptRequestInfo,
    pub response: Option<&'a ScriptResponseInfo>,
    pub info: &'a ScriptInfo,
    pub settings: &'a Settings,
}

#[derive(Clone, Debug, Default)]
pub struct ScriptOutcome {
    pub tests: Vec<TestResult>,
    pub logs: Vec<String>,
    pub error: Option<String>,
    pub bag: VarBag,
    pub dirty_scopes: Vec<String>,
    pub request_headers: Vec<(String, String)>,
}

struct ScriptHost {
    bag: VarBag,
    dirty: BTreeSet<String>,
    logs: Vec<String>,
    tests: Vec<TestResult>,
    request: ScriptRequestInfo,
    response: Option<ScriptResponseInfo>,
    info: ScriptInfo,
    settings: Settings,
}

thread_local! {
    static HOST: RefCell<Option<ScriptHost>> = const { RefCell::new(None) };
}

fn with_host<R>(f: impl FnOnce(&mut ScriptHost) -> R) -> Option<R> {
    HOST.with(|cell| cell.borrow_mut().as_mut().map(f))
}

fn arg_str(args: &[JsValue], i: usize, ctx: &mut Context) -> String {
    match args.get(i) {
        Some(v) if !v.is_null() && !v.is_undefined() => v
            .to_string(ctx)
            .map(|s| s.to_std_string_escaped())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn ret_str(s: String) -> JsValue {
    JsValue::from(JsString::from(s))
}

// ---------------------------------------------------------------------------
// Native hooks
// ---------------------------------------------------------------------------

fn af_var_get(
    _this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> boa_engine::JsResult<JsValue> {
    let scope = arg_str(args, 0, ctx);
    let key = arg_str(args, 1, ctx);
    // `pm.variables.get` (scope "local") searches every scope; others are scope-strict.
    let val = with_host(|h| {
        if scope == "local" {
            h.bag.lookup(&key).map(|s| s.to_string())
        } else {
            h.bag.scope(&scope).and_then(|m| m.get(&key).cloned())
        }
    });
    Ok(match val.flatten() {
        Some(s) => ret_str(s),
        None => JsValue::null(),
    })
}

fn af_var_set(
    _this: &JsValue,
    args: &[JsValue],
    _ctx: &mut Context,
) -> boa_engine::JsResult<JsValue> {
    let scope = arg_str(args, 0, _ctx);
    let key = arg_str(args, 1, _ctx);
    let val = arg_str(args, 2, _ctx);
    with_host(|h| {
        // Writes always go to the named scope (pm.environment.set writes environment).
        if let Some(map) = h.bag.scope_mut(&scope) {
            map.insert(key.clone(), val);
            h.dirty.insert(scope);
        }
    });
    Ok(JsValue::undefined())
}

fn af_var_unset(
    _this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> boa_engine::JsResult<JsValue> {
    let scope = arg_str(args, 0, ctx);
    let key = arg_str(args, 1, ctx);
    with_host(|h| {
        if let Some(map) = h.bag.scope_mut(&scope) {
            map.remove(&key);
            h.dirty.insert(scope);
        }
    });
    Ok(JsValue::undefined())
}

fn af_var_json(
    _this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> boa_engine::JsResult<JsValue> {
    let scope = arg_str(args, 0, ctx);
    let json = with_host(|h| {
        let map = h.bag.scope(&scope).cloned().unwrap_or_default();
        serde_json::to_string(&map).unwrap_or_else(|_| "{}".into())
    })
    .unwrap_or_else(|| "{}".into());
    Ok(ret_str(json))
}

fn af_log(_this: &JsValue, args: &[JsValue], ctx: &mut Context) -> boa_engine::JsResult<JsValue> {
    let level = arg_str(args, 0, ctx);
    let msg = arg_str(args, 1, ctx);
    with_host(|h| {
        if level == "error" {
            h.logs.push(format!("ERROR: {msg}"));
        } else if level == "warn" {
            h.logs.push(format!("WARN: {msg}"));
        } else {
            h.logs.push(msg);
        }
    });
    Ok(JsValue::undefined())
}

fn af_test_record(
    _this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> boa_engine::JsResult<JsValue> {
    let name = arg_str(args, 0, ctx);
    let passed = args.get(1).map(|v| v.to_boolean()).unwrap_or(false);
    let error = arg_str(args, 2, ctx);
    with_host(|h| {
        h.tests.push(TestResult {
            name,
            passed,
            error: if passed || error.is_empty() {
                None
            } else {
                Some(error)
            },
        })
    });
    Ok(JsValue::undefined())
}

fn af_req_info(
    _this: &JsValue,
    _args: &[JsValue],
    _ctx: &mut Context,
) -> boa_engine::JsResult<JsValue> {
    let json = with_host(|h| {
        serde_json::json!({
            "method": h.request.method,
            "url": h.request.url,
            "headers": h.request.headers,
            "body": h.request.body,
        })
        .to_string()
    })
    .unwrap_or_else(|| "{}".into());
    Ok(ret_str(json))
}

fn af_req_header_upsert(
    _this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> boa_engine::JsResult<JsValue> {
    let key = arg_str(args, 0, ctx);
    let value = arg_str(args, 1, ctx);
    with_host(|h| {
        if let Some(existing) = h
            .request
            .headers
            .iter_mut()
            .find(|(k, _)| k.eq_ignore_ascii_case(&key))
        {
            existing.1 = value.clone();
        } else {
            h.request.headers.push((key.clone(), value.clone()));
        }
    });
    Ok(JsValue::undefined())
}

fn af_req_header_remove(
    _this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> boa_engine::JsResult<JsValue> {
    let key = arg_str(args, 0, ctx);
    with_host(|h| {
        h.request
            .headers
            .retain(|(k, _)| !k.eq_ignore_ascii_case(&key));
    });
    Ok(JsValue::undefined())
}

fn af_resp_info(
    _this: &JsValue,
    _args: &[JsValue],
    _ctx: &mut Context,
) -> boa_engine::JsResult<JsValue> {
    let json = with_host(|h| match &h.response {
        Some(r) => serde_json::json!({
            "code": r.code,
            "status": r.status,
            "responseTime": r.response_time,
            "size": r.size,
            "headers": r.headers,
            "body": r.body,
        })
        .to_string(),
        None => String::new(),
    })
    .unwrap_or_default();
    Ok(ret_str(json))
}

fn af_info(
    _this: &JsValue,
    _args: &[JsValue],
    _ctx: &mut Context,
) -> boa_engine::JsResult<JsValue> {
    let json = with_host(|h| {
        serde_json::json!({
            "requestName": h.info.request_name,
            "eventName": h.info.event,
            "iteration": h.info.iteration,
            "iterationCount": h.info.iteration_count,
        })
        .to_string()
    })
    .unwrap_or_else(|| "{}".into());
    Ok(ret_str(json))
}

fn af_send_req(
    _this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> boa_engine::JsResult<JsValue> {
    let method = arg_str(args, 0, ctx).to_uppercase();
    let url_raw = arg_str(args, 1, ctx);
    let headers_json = arg_str(args, 2, ctx);
    let body = arg_str(args, 3, ctx);
    let result = with_host(|h| {
        let url = h.bag.resolve(&url_raw);
        let mut headers: Vec<(String, String)> = Vec::new();
        if let Ok(serde_json::Value::Object(map)) =
            serde_json::from_str::<serde_json::Value>(&headers_json)
        {
            for (k, v) in map {
                headers.push((k, h.bag.resolve(v.as_str().unwrap_or_default())));
            }
        }
        let prepared = crate::http::PreparedRequest {
            method: if method.is_empty() {
                "GET".into()
            } else {
                method.clone()
            },
            url,
            headers,
            body: if body.is_empty() {
                crate::http::PreparedBody::None
            } else {
                crate::http::PreparedBody::Bytes(body.clone().into_bytes())
            },
            digest: None,
            ntlm: None,
            body_preview: body.clone(),
        };
        match crate::http::send(&prepared, &h.settings) {
            Ok(resp) => serde_json::json!({
                "code": resp.status,
                "status": resp.status_text,
                "time": resp.duration_ms,
                "headers": resp.headers,
                "body": resp.body_text(),
            })
            .to_string(),
            Err(e) => serde_json::json!({
                "code": 0,
                "status": e,
                "time": 0,
                "headers": [],
                "body": "",
                "error": e,
            })
            .to_string(),
        }
    })
    .unwrap_or_else(|| "{}".into());
    Ok(ret_str(result))
}

// ---------------------------------------------------------------------------
// JS prelude (defines console + pm.* on top of the native hooks)
// ---------------------------------------------------------------------------

fn af_crypto(
    _this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> boa_engine::JsResult<JsValue> {
    let op = arg_str(args, 0, ctx).to_ascii_lowercase();
    let a = arg_str(args, 1, ctx);
    let b = arg_str(args, 2, ctx);
    let out: String = match op.as_str() {
        "sha256" => crate::auth::sha256_hex(a.as_bytes()),
        "md5" => crate::auth::md5_hex(a.as_bytes()),
        "hmacsha256" | "hmac_sha256" => {
            let mac = crate::auth::hmac_sha256(a.as_bytes(), b.as_bytes());
            mac.iter().map(|x| format!("{x:02x}")).collect()
        }
        "hmacsha1" | "hmac_sha1" => {
            let mac = crate::auth::hmac_sha1(a.as_bytes(), b.as_bytes());
            mac.iter().map(|x| format!("{x:02x}")).collect()
        }
        "base64encode" | "base64" => crate::auth::base64_encode(a.as_bytes()),
        "base64decode" => match crate::auth::base64_decode(&a) {
            Some(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            None => String::new(),
        },
        _ => String::new(),
    };
    Ok(ret_str(out))
}

const PRELUDE: &str = r#"
var __fmt = function (v) {
  try {
    if (typeof v === 'string') { return v; }
    if (v === undefined) { return 'undefined'; }
    return JSON.stringify(v);
  } catch (e) { return String(v); }
};
var console = {
  log: function () { var p = []; for (var i = 0; i < arguments.length; i++) { p.push(__fmt(arguments[i])); } __af_log('log', p.join(' ')); },
  info: function () { var p = []; for (var i = 0; i < arguments.length; i++) { p.push(__fmt(arguments[i])); } __af_log('log', p.join(' ')); },
  warn: function () { var p = []; for (var i = 0; i < arguments.length; i++) { p.push(__fmt(arguments[i])); } __af_log('warn', p.join(' ')); },
  error: function () { var p = []; for (var i = 0; i < arguments.length; i++) { p.push(__fmt(arguments[i])); } __af_log('error', p.join(' ')); }
};
var __deepEqual = function (a, b) {
  if (a === b) { return true; }
  if (a === null || b === null || typeof a !== 'object' || typeof b !== 'object') { return false; }
  if (Array.isArray(a) !== Array.isArray(b)) { return false; }
  var ka = Object.keys(a), kb = Object.keys(b);
  if (ka.length !== kb.length) { return false; }
  for (var i = 0; i < ka.length; i++) { if (!__deepEqual(a[ka[i]], b[ka[i]])) { return false; } }
  return true;
};
var __Expectation = function (v) { this._v = v; this._neg = false; this._kind = null; };
__Expectation.prototype = {
  get to() { return this; },
  get be() { return this; },
  get have() { return this; },
  get that() { return this; },
  get and() { return this; },
  get is() { return this; },
  get not() { this._neg = !this._neg; return this; },
  get a() { this._kind = 'type'; return this; },
  get an() { this._kind = 'type'; return this; },
  get ok() { this._assert(!(!this._v), 'expected value to be truthy'); return this; },
  get true() { this._assert(this._v === true, 'expected value to be true'); return this; },
  get false() { this._assert(this._v === false, 'expected value to be false'); return this; },
  get empty() { var v = this._v; var len = (v && typeof v === 'object') ? Object.keys(v).length : (v === undefined || v === null ? 0 : v.length); this._assert(len === 0, 'expected value to be empty'); return this; },
  equal: function (x) { this._assert(this._v === x, 'expected ' + __fmt(this._v) + (this._neg ? ' not' : '') + ' to equal ' + __fmt(x)); return this; },
  eql: function (x) { this._assert(__deepEqual(this._v, x), 'expected ' + __fmt(this._v) + (this._neg ? ' not' : '') + ' to deeply equal ' + __fmt(x)); return this; },
  above: function (n) { this._assert(this._v > n, 'expected ' + __fmt(this._v) + ' to be above ' + n); return this; },
  below: function (n) { this._assert(this._v < n, 'expected ' + __fmt(this._v) + ' to be below ' + n); return this; },
  least: function (n) { this._assert(this._v >= n, 'expected ' + __fmt(this._v) + ' to be at least ' + n); return this; },
  most: function (n) { this._assert(this._v <= n, 'expected ' + __fmt(this._v) + ' to be at most ' + n); return this; },
  within: function (a, b) { this._assert(this._v >= a && this._v <= b, 'expected ' + __fmt(this._v) + ' to be within ' + a + '..' + b); return this; },
  include: function (x) {
    var v = this._v, ok = false;
    if (typeof v === 'string') { ok = v.indexOf(x) !== -1; }
    else if (Array.isArray(v)) { for (var i = 0; i < v.length; i++) { if (__deepEqual(v[i], x)) { ok = true; } } }
    else if (v && typeof v === 'object') { ok = (x in v); }
    this._assert(ok, 'expected ' + __fmt(v) + ' to include ' + __fmt(x));
    return this;
  },
  match: function (re) { this._assert(new RegExp(re).test(String(this._v)), 'expected ' + __fmt(this._v) + ' to match ' + re); return this; },
  property: function (k, v) {
    var o = this._v, has = (typeof o === 'object' && o !== null && k in o);
    var ok = has && (arguments.length < 2 || __deepEqual(o[k], v));
    this._assert(ok, 'expected object to have property ' + k + (arguments.length > 1 ? ' = ' + __fmt(v) : ''));
    return this;
  },
  lengthOf: function (n) { var len = (this._v === null || this._v === undefined) ? undefined : this._v.length; this._assert(len === n, 'expected length ' + len + ' to equal ' + n); return this; },
  length: function (n) { return this.lengthOf(n); },
  oneOf: function (list) { var ok = false; for (var i = 0; i < list.length; i++) { if (__deepEqual(this._v, list[i])) { ok = true; } } this._assert(ok, 'expected ' + __fmt(this._v) + ' to be one of ' + __fmt(list)); return this; },
  _assert: function (ok, msg) { if (this._neg) { ok = !ok; msg = msg.replace('expected', 'expected not'); } if (!ok) { throw new Error(msg); } }
};
var __expect = function (v) { return new __Expectation(v); };
var __mkScope = function (scope) {
  return {
    get: function (key) { var v = __af_var_get(scope, key); return (v === null || v === undefined) ? undefined : v; },
    set: function (key, value) { __af_var_set(scope, String(key), (value === null || value === undefined) ? '' : String(value)); },
    unset: function (key) { __af_var_unset(scope, String(key)); },
    has: function (key) { var v = __af_var_get(scope, key); return v !== null && v !== undefined; },
    replaceIn: function (tpl) { return String(tpl).replace(/\{\{\s*([^{}]+?)\s*\}\}/g, function (m, k) { var v = __af_var_get(scope, k); return (v === null || v === undefined) ? m : v; }); },
    toObject: function () { return JSON.parse(__af_var_json(scope)); }
  };
};
var __reqInfo = JSON.parse(__af_req_info());
var __headerBag = function () {
  return {
    get: function (key) { for (var i = 0; i < __reqInfo.headers.length; i++) { if (__reqInfo.headers[i][0].toLowerCase() === String(key).toLowerCase()) { return __reqInfo.headers[i][1]; } } return undefined; },
    has: function (key) { return this.get(key) !== undefined; },
    all: function () { return __reqInfo.headers.slice(); },
    add: function (h) { var k = (h && typeof h === 'object' && h.key !== undefined) ? h.key : h; var v = (h && typeof h === 'object' && h.value !== undefined) ? h.value : arguments[1]; __af_req_header_upsert(String(k), String(v)); __reqInfo.headers.push([String(k), String(v)]); },
    upsert: function (h) { this.add.apply(this, arguments); },
    remove: function (key) { for (var i = __reqInfo.headers.length - 1; i >= 0; i--) { if (__reqInfo.headers[i][0].toLowerCase() === String(key).toLowerCase()) { __reqInfo.headers.splice(i, 1); } } __af_req_header_remove(String(key)); }
  };
};
var pm = {
  variables: __mkScope('local'),
  environment: __mkScope('environment'),
  collectionVariables: __mkScope('collection'),
  globals: __mkScope('global'),
  global: __mkScope('global'),
  iterationData: __mkScope('data'),
  info: JSON.parse(__af_info()),
  expect: __expect,
  crypto: {
    sha256: function (s) { return __af_crypto('sha256', String(s), ''); },
    md5: function (s) { return __af_crypto('md5', String(s), ''); },
    hmacSha256: function (key, data) { return __af_crypto('hmacSha256', String(key), String(data)); },
    hmacSha1: function (key, data) { return __af_crypto('hmacSha1', String(key), String(data)); },
    base64Encode: function (s) { return __af_crypto('base64Encode', String(s), ''); },
    base64Decode: function (s) { return __af_crypto('base64Decode', String(s), ''); }
  },
  test: function (name, fn) {
    try { fn(); __af_test_record(String(name), true, ''); }
    catch (e) { __af_test_record(String(name), false, String((e && e.message) || e)); }
  },
  request: {
    method: __reqInfo.method,
    url: { raw: __reqInfo.url, toString: function () { return __reqInfo.url; } },
    headers: __headerBag(),
    body: { raw: __reqInfo.body, toString: function () { return __reqInfo.body; } }
  }
};
pm.sendRequest = function (req, cb) {
  var m = 'GET', u = '', h = {}, b = '';
  if (typeof req === 'string') { u = req; }
  else if (req) {
    m = req.method || 'GET'; u = req.url || '';
    if (req.header) { h = req.header; }
    if (req.headers) { h = req.headers; }
    if (req.body !== undefined && req.body !== null) { b = (typeof req.body === 'string') ? req.body : JSON.stringify(req.body); }
  }
  var raw = __af_send_req(m, u, JSON.stringify(h || {}), b);
  var r = JSON.parse(raw);
  var hdrs = r.headers || [];
  var res = {
    code: r.code, status: r.status, responseTime: r.time,
    headers: {
      get: function (k) { for (var i = 0; i < hdrs.length; i++) { if (hdrs[i][0].toLowerCase() === String(k).toLowerCase()) { return hdrs[i][1]; } } return undefined; },
      has: function (k) { return this.get(k) !== undefined; },
      all: function () { return hdrs.slice(); }
    },
    text: function () { return r.body; },
    json: function () { return JSON.parse(r.body); }
  };
  if (typeof cb === 'function') { cb(null, res); }
  return res;
};
var __respRaw = __af_resp_info();
if (__respRaw) {
  var __r = JSON.parse(__respRaw);
  var __rh = __r.headers || [];
  var __rhBag = {
    get: function (k) { for (var i = 0; i < __rh.length; i++) { if (__rh[i][0].toLowerCase() === String(k).toLowerCase()) { return __rh[i][1]; } } return undefined; },
    has: function (k) { return this.get(k) !== undefined; },
    all: function () { return __rh.slice(); },
    toObject: function () { var o = {}; for (var i = 0; i < __rh.length; i++) { o[__rh[i][0]] = __rh[i][1]; } return o; }
  };
  var __resp = {
    code: __r.code,
    status: __r.status,
    responseTime: __r.responseTime,
    size: __r.size,
    headers: __rhBag,
    text: function () { return __r.body; },
    json: function () { return JSON.parse(__r.body); },
    to: {
      have: {
        status: function (code) { if (__r.code !== code) { throw new Error('expected response to have status code ' + code + ' but got ' + __r.code); } return this; },
        header: function (k, v) { var got = __rhBag.get(k); if (got === undefined) { throw new Error('expected response to have header ' + k); } if (arguments.length > 1 && String(got) !== String(v)) { throw new Error('expected header ' + k + ' to be ' + v + ' but got ' + got); } return this; }
      },
      be: {
        get ok() { if (__r.code < 200 || __r.code >= 300) { throw new Error('expected response to be ok but got ' + __r.code); } return this; }
      }
    }
  };
  pm.response = __resp;
}
"#;

/// Run a list of scripts in order against one request/response context.
pub fn run(input: ScriptInput<'_>) -> ScriptOutcome {
    let scripts: Vec<&String> = input
        .scripts
        .iter()
        .filter(|s| !s.trim().is_empty())
        .collect();
    let mut outcome = ScriptOutcome {
        bag: input.bag.clone(),
        request_headers: input.request.headers.clone(),
        ..Default::default()
    };
    if scripts.is_empty() {
        return outcome;
    }

    HOST.with(|cell| {
        *cell.borrow_mut() = Some(ScriptHost {
            bag: input.bag.clone(),
            dirty: BTreeSet::new(),
            logs: Vec::new(),
            tests: Vec::new(),
            request: input.request.clone(),
            response: input.response.cloned(),
            info: input.info.clone(),
            settings: input.settings.clone(),
        });
    });

    let mut ctx = Context::default();
    ctx.runtime_limits_mut()
        .set_loop_iteration_limit(20_000_000);

    #[allow(clippy::type_complexity)]
    let natives: [(
        &str,
        usize,
        fn(&JsValue, &[JsValue], &mut Context) -> boa_engine::JsResult<JsValue>,
    ); 12] = [
        ("__af_var_get", 2, af_var_get),
        ("__af_var_set", 3, af_var_set),
        ("__af_var_unset", 2, af_var_unset),
        ("__af_var_json", 1, af_var_json),
        ("__af_log", 2, af_log),
        ("__af_test_record", 3, af_test_record),
        ("__af_req_info", 0, af_req_info),
        ("__af_req_header_upsert", 2, af_req_header_upsert),
        ("__af_req_header_remove", 1, af_req_header_remove),
        ("__af_resp_info", 0, af_resp_info),
        ("__af_info", 0, af_info),
        ("__af_crypto", 3, af_crypto),
    ];
    let mut setup_err: Option<String> = None;
    for (name, len, f) in natives {
        if let Err(e) =
            ctx.register_global_callable(JsString::from(name), len, NativeFunction::from_fn_ptr(f))
        {
            setup_err = Some(format!("script setup failed: {e}"));
            break;
        }
    }
    if setup_err.is_none() {
        // separate registration for af_send_req to keep array types simple
        if let Err(e) = ctx.register_global_callable(
            JsString::from("__af_send_req"),
            4,
            NativeFunction::from_fn_ptr(af_send_req),
        ) {
            setup_err = Some(format!("script setup failed: {e}"));
        }
    }
    if setup_err.is_none() {
        if let Err(e) = ctx.eval(Source::from_bytes(PRELUDE)) {
            setup_err = Some(format!("script prelude failed: {}", clean_error(&e)));
        }
    }

    if let Some(err) = setup_err {
        outcome.error = Some(err);
    } else {
        for script in scripts {
            if let Err(e) = ctx.eval(Source::from_bytes(script.as_str())) {
                let msg = clean_error(&e);
                outcome.error = Some(match outcome.error.take() {
                    Some(prev) => format!("{prev}\n{msg}"),
                    None => msg,
                });
                break;
            }
        }
    }

    let host = HOST.with(|cell| cell.borrow_mut().take());
    if let Some(host) = host {
        outcome.tests = host.tests;
        outcome.logs = host.logs;
        outcome.bag = host.bag;
        outcome.dirty_scopes = host.dirty.into_iter().collect();
        outcome.request_headers = host.request.headers;
    }
    outcome
}

fn clean_error(e: &boa_engine::JsError) -> String {
    let s = e.to_string();
    // Boa's Display includes the source line prefix "Uncaught ..."; trim to one readable line.
    let s = s.strip_prefix("Uncaught ").unwrap_or(&s).trim().to_string();
    if s.len() > 600 {
        s.chars().take(600).collect::<String>() + "…"
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_s(src: &str) -> ScriptOutcome {
        let req = ScriptRequestInfo {
            method: "GET".into(),
            url: "https://api.test/x".into(),
            headers: vec![("Accept".into(), "*/*".into())],
            body: String::new(),
        };
        let resp = ScriptResponseInfo {
            code: 200,
            status: "OK".into(),
            response_time: 12,
            size: 20,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: r#"{"ok":true,"token":"abc123","items":[1,2,3]}"#.into(),
        };
        let mut bag = VarBag::default();
        bag.environment
            .insert("base".into(), "https://api.test".into());
        let scripts = vec![src.to_string()];
        let info = ScriptInfo {
            request_name: "t".into(),
            event: "test".into(),
            iteration: 1,
            iteration_count: 1,
        };
        run(ScriptInput {
            scripts: &scripts,
            bag: &bag,
            request: &req,
            response: Some(&resp),
            info: &info,
            settings: &Settings::default(),
        })
    }

    #[test]
    fn pre_request_sets_environment_variable() {
        let req = ScriptRequestInfo::default();
        let mut bag = VarBag::default();
        let scripts = vec![r#"pm.environment.set("token", "xyz"); pm.variables.set("tmp", "1"); console.log("hello", 42);"#.to_string()];
        let out = run(ScriptInput {
            scripts: &scripts,
            bag: &mut bag,
            request: &req,
            response: None,
            info: &ScriptInfo::default(),
            settings: &Settings::default(),
        });
        assert_eq!(out.error, None);
        assert_eq!(
            out.bag.environment.get("token").map(|s| s.as_str()),
            Some("xyz")
        );
        assert_eq!(out.bag.local.get("tmp").map(|s| s.as_str()), Some("1"));
        assert!(out.dirty_scopes.contains(&"environment".to_string()));
        assert_eq!(out.logs, vec!["hello 42".to_string()]);
    }

    #[test]
    fn tests_pass_and_fail_with_expect() {
        let out = run_s(
            r#"
            pm.test("status is 200", function () { pm.response.to.have.status(200); });
            pm.test("json ok is true", function () { pm.expect(pm.response.json().ok).to.equal(true); });
            pm.test("failing test", function () { pm.expect(pm.response.code).to.equal(201); });
            pm.test("header content type", function () { pm.expect(pm.response.headers.get("Content-Type")).to.include("json"); });
            pm.test("array length", function () { pm.expect(pm.response.json().items).to.have.lengthOf(3); });
            "#,
        );
        assert_eq!(out.error, None, "{:?}", out.error);
        assert_eq!(out.tests.len(), 5);
        let names: Vec<(String, bool)> = out
            .tests
            .iter()
            .map(|t| (t.name.clone(), t.passed))
            .collect();
        assert_eq!(
            names,
            vec![
                ("status is 200".to_string(), true),
                ("json ok is true".to_string(), true),
                ("failing test".to_string(), false),
                ("header content type".to_string(), true),
                ("array length".to_string(), true),
            ]
        );
        assert!(out.tests[2]
            .error
            .as_ref()
            .unwrap()
            .contains("expected 200 to equal 201"));
    }

    #[test]
    fn post_script_chains_response_value_into_environment() {
        let out = run_s(r#"pm.environment.set("token", pm.response.json().token);"#);
        assert_eq!(out.error, None);
        assert_eq!(
            out.bag.environment.get("token").map(|s| s.as_str()),
            Some("abc123")
        );
    }

    #[test]
    fn request_headers_can_be_modified() {
        let req = ScriptRequestInfo {
            method: "GET".into(),
            url: "https://api.test/x".into(),
            headers: vec![("Accept".into(), "*/*".into())],
            body: String::new(),
        };
        let scripts = vec![
            r#"pm.request.headers.upsert({key: "X-Sign", value: "sig"}); pm.request.headers.remove("Accept");"#.to_string(),
        ];
        let out = run(ScriptInput {
            scripts: &scripts,
            bag: &VarBag::default(),
            request: &req,
            response: None,
            info: &ScriptInfo::default(),
            settings: &Settings::default(),
        });
        assert_eq!(out.error, None);
        assert_eq!(
            out.request_headers,
            vec![("X-Sign".to_string(), "sig".to_string())]
        );
    }

    #[test]
    fn syntax_error_reports_message() {
        let out = run_s("pm.test('x', function () {");
        assert!(out.error.is_some());
        assert!(out.tests.is_empty());
    }

    #[test]
    fn scope_replace_in_and_to_object() {
        let out = run_s(
            r#"
            pm.environment.set("host", "h.test");
            var obj = pm.environment.toObject();
            pm.test("toObject", function () { pm.expect(obj.host).to.equal("h.test"); });
            pm.test("replaceIn", function () { pm.expect(pm.environment.replaceIn("a/{{host}}")).to.equal("a/h.test"); });
            "#,
        );
        assert_eq!(out.error, None, "{:?}", out.error);
        assert!(out.tests.iter().all(|t| t.passed), "{:?}", out.tests);
    }

    #[test]
    fn infinite_loop_is_stopped_by_loop_limit() {
        let out = run_s("while (true) {}");
        assert!(out.error.is_some());
    }
    #[test]
    fn pm_crypto_helpers_work() {
        let out = run_s(
            r#"
            pm.test("sha256", function () { pm.expect(pm.crypto.sha256("abc")).to.equal("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"); });
            pm.test("md5", function () { pm.expect(pm.crypto.md5("abc")).to.equal("900150983cd24fb0d6963f7d28e17f72"); });
            pm.test("hmac", function () { pm.expect(pm.crypto.hmacSha256("key", "data").length).to.equal(64); });
            pm.test("b64", function () { pm.expect(pm.crypto.base64Encode("hi")).to.equal("aGk="); pm.expect(pm.crypto.base64Decode("aGk=")).to.equal("hi"); });
        "#,
        );
        assert!(out.error.is_none(), "{:?}", out.error);
        assert_eq!(out.tests.len(), 4, "{:?}", out.tests);
        assert!(out.tests.iter().all(|t| t.passed), "{:?}", out.tests);
    }
}
