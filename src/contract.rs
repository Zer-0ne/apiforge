//! OpenAPI 3 / Swagger 2 contract validation for responses + spec-driven mock data.

use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractReport {
    pub operation: String,
    pub status: u16,
    pub status_checked: bool,
    pub schema_checked: bool,
    pub violations: Vec<String>,
    pub notes: Vec<String>,
}

impl ContractReport {
    pub fn ok(&self) -> bool {
        self.violations.is_empty()
    }

    pub fn to_text(&self) -> String {
        let mut out = format!(
            "CONTRACT {} — {} → HTTP {}\n",
            if self.ok() { "PASS" } else { "FAIL" },
            self.operation,
            self.status
        );
        out.push_str(&format!(
            "status documented: {} · schema validated: {}\n",
            self.status_checked, self.schema_checked
        ));
        if self.violations.is_empty() {
            out.push_str("(no violations)\n");
        } else {
            for v in &self.violations {
                out.push_str(&format!("- {v}\n"));
            }
        }
        for n in &self.notes {
            out.push_str(&format!("note: {n}\n"));
        }
        out
    }
}

/// Generated sample operation for spec-driven mocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpecOperation {
    pub method: String,
    pub path: String,
    pub status: u16,
    pub content_type: String,
    pub body: String,
}

/// Parse an OpenAPI/Swagger document (JSON or YAML).
pub fn parse_doc(text: &str) -> Result<Value, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("OpenAPI spec is empty".into());
    }
    if trimmed.starts_with('{') {
        serde_json::from_str(trimmed).map_err(|e| format!("Invalid OpenAPI JSON: {e}"))
    } else {
        let y: serde_yaml::Value =
            serde_yaml::from_str(trimmed).map_err(|e| format!("Invalid OpenAPI YAML: {e}"))?;
        serde_json::to_value(y).map_err(|e| format!("Could not convert YAML spec: {e}"))
    }
}

/// Resolve a local `$ref` (`#/components/schemas/X` or `#/definitions/X`).
pub fn resolve_ref<'a>(doc: &'a Value, schema: &'a Value) -> &'a Value {
    let mut cur = schema;
    for _ in 0..16 {
        let Some(r) = cur.get("$ref").and_then(|r| r.as_str()) else {
            return cur;
        };
        let Some(path) = r.strip_prefix("#/") else {
            return cur;
        };
        let mut node = doc;
        let mut ok = true;
        for part in path.split('/') {
            let part = part.replace("~1", "/").replace("~0", "~");
            match node.get(&part) {
                Some(n) => node = n,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            return cur;
        }
        cur = node;
    }
    cur
}

fn strip_url(url: &str) -> String {
    let u = url.trim();
    let path_start = if let Some(i) = u.find("://") {
        match u[i + 3..].find('/') {
            Some(j) => i + 3 + j,
            None => return "/".into(),
        }
    } else if let Some(i) = u.find('/') {
        i
    } else {
        return "/".into();
    };
    let path_and_query = &u[path_start..];
    path_and_query.split('?').next().unwrap_or("/").to_string()
}

fn path_matches(template: &str, actual: &str) -> bool {
    let t: Vec<&str> = template.trim_matches('/').split('/').collect();
    let a: Vec<&str> = actual.trim_matches('/').split('/').collect();
    if t.len() != a.len() {
        return false;
    }
    for (ts, as_) in t.iter().zip(a.iter()) {
        if ts.starts_with('{') && ts.ends_with('}') {
            if as_.is_empty() {
                return false;
            }
        } else if ts != as_ {
            return false;
        }
    }
    true
}

fn find_operation<'a>(
    doc: &'a Value,
    method: &str,
    url: &str,
) -> Option<(String, &'a Value, String)> {
    let actual = strip_url(url);
    let paths = doc.get("paths")?.as_object()?;
    for (tpl, item) in paths {
        if path_matches(tpl, &actual) {
            if let Some(op) = item.get(method.to_ascii_lowercase().as_str()) {
                return Some((tpl.clone(), op, method.to_ascii_lowercase()));
            }
        }
    }
    None
}

fn schema_of_response<'a>(doc: &'a Value, op: &'a Value, status: u16) -> Option<(&'a Value, bool)> {
    let responses = op.get("responses")?.as_object()?;
    let key_exact = status.to_string();
    let key_class = format!("{}XX", status / 100);
    let (resp_key, node) = responses
        .get_key_value(&key_exact)
        .or_else(|| responses.get_key_value(&key_class))
        .or_else(|| responses.get_key_value("default"))?;
    let status_documented = resp_key != "default";
    let resp = resolve_ref(doc, node);
    if let Some(schema) = resp.get("schema") {
        return Some((resolve_ref(doc, schema), status_documented));
    }
    if let Some(content) = resp.get("content") {
        if let Some(obj) = content.as_object() {
            let media = obj.get("application/json").or_else(|| obj.values().next());
            if let Some(media) = media {
                if let Some(schema) = media.get("schema") {
                    return Some((resolve_ref(doc, schema), status_documented));
                }
            }
        }
    }
    if let Some(examples) = resp.get("examples") {
        if let Some(obj) = examples.as_object() {
            if let Some(v) = obj.get("application/json").or_else(|| obj.values().next()) {
                return Some((v, status_documented));
            }
        }
    }
    None
}

fn json_type_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                "integer"
            } else {
                "number"
            }
        }
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Validate `value` against a JSON-schema subset (OpenAPI 3.0 / Swagger 2).
pub fn validate_schema(
    doc: &Value,
    schema: &Value,
    value: &Value,
    path: &str,
    violations: &mut Vec<String>,
) {
    validate_schema_depth(doc, schema, value, path, violations, 0);
}

fn validate_schema_depth(
    doc: &Value,
    schema: &Value,
    value: &Value,
    path: &str,
    violations: &mut Vec<String>,
    depth: usize,
) {
    if depth > 24 || violations.len() > 50 {
        return;
    }
    let schema = resolve_ref(doc, schema);
    if let Some(b) = schema.as_bool() {
        if !b {
            violations.push(format!("{path}: schema disallows any value"));
        }
        return;
    }
    let Some(obj) = schema.as_object() else {
        return;
    };
    if let Some(Value::Array(list)) = obj.get("enum") {
        if !list.iter().any(|e| e == value) {
            violations.push(format!("{path}: value {} not in enum {:?}", value, list));
        }
    }
    let nullable = schema.get("nullable").and_then(|n| n.as_bool()) == Some(true)
        || schema.get("x-nullable").and_then(|n| n.as_bool()) == Some(true);
    if nullable && value.is_null() {
        return;
    }
    if let Some(all) = obj.get("allOf").and_then(|a| a.as_array()) {
        for sub in all {
            validate_schema_depth(doc, sub, value, path, violations, depth + 1);
        }
    }
    for key in ["oneOf", "anyOf"] {
        if let Some(list) = obj.get(key).and_then(|a| a.as_array()) {
            let mut ok = false;
            for sub in list {
                let mut tmp = Vec::new();
                validate_schema_depth(doc, sub, value, path, &mut tmp, depth + 1);
                if tmp.is_empty() {
                    ok = true;
                    break;
                }
            }
            if !ok {
                violations.push(format!("{path}: value does not match any {key} schema"));
                return;
            }
        }
    }
    if let Some(ty) = obj.get("type").and_then(|t| t.as_str()) {
        let actual = json_type_of(value);
        let ty_list: Vec<&str> = ty.split('|').collect();
        let ok = match ty {
            "integer" => actual == "integer" || actual == "number",
            "number" => actual == "number" || actual == "integer",
            "string" => {
                if actual == "string" {
                    true
                } else if let Some(fmt) = obj.get("format").and_then(|f| f.as_str()) {
                    // OpenAPI 3.0 marks binary formats as string but allows base64 text.
                    fmt == "binary" && actual == "string"
                } else {
                    false
                }
            }
            other => {
                ty_list.contains(&actual)
                    || matches!(other, "file" | "binary") && actual == "string"
            }
        };
        if !ok {
            violations.push(format!("{path}: expected type {ty}, got {actual}"));
            return;
        }
    }
    if let Some(Value::Object(props)) = obj.get("properties") {
        if let Some(map) = value.as_object() {
            if let Some(required) = obj.get("required").and_then(|r| r.as_array()) {
                for r in required {
                    if let Some(key) = r.as_str() {
                        if !map.contains_key(key) {
                            violations.push(format!("{path}.{key}: required property missing"));
                        }
                    }
                }
            }
            for (key, val) in map {
                if let Some(ps) = props.get(key) {
                    validate_schema_depth(
                        doc,
                        ps,
                        val,
                        &format!("{path}.{key}"),
                        violations,
                        depth + 1,
                    );
                } else if obj.get("additionalProperties") == Some(&Value::Bool(false)) {
                    violations.push(format!("{path}.{key}: additional property not allowed"));
                } else if let Some(ap) = obj.get("additionalProperties") {
                    if ap.is_object() {
                        validate_schema_depth(
                            doc,
                            ap,
                            val,
                            &format!("{path}.{key}"),
                            violations,
                            depth + 1,
                        );
                    }
                }
            }
        }
    } else if let Some(required) = obj.get("required").and_then(|r| r.as_array()) {
        if let Some(map) = value.as_object() {
            for r in required {
                if let Some(key) = r.as_str() {
                    if !map.contains_key(key) {
                        violations.push(format!("{path}.{key}: required property missing"));
                    }
                }
            }
        } else if !value.is_object() && value.is_null() {
            violations.push(format!("{path}: required properties missing (null)"));
        }
    }
    if let Some(items) = obj.get("items") {
        if let Some(arr) = value.as_array() {
            for (i, v) in arr.iter().enumerate() {
                validate_schema_depth(
                    doc,
                    items,
                    v,
                    &format!("{path}[{i}]"),
                    violations,
                    depth + 1,
                );
            }
        }
    }
}

/// Validate a response against the collection's OpenAPI/Swagger document.
pub fn validate_response(
    spec_text: &str,
    method: &str,
    url: &str,
    status: u16,
    body: &str,
) -> Result<ContractReport, String> {
    let doc = parse_doc(spec_text)?;
    let Some((tpl, op, m)) = find_operation(&doc, method, url) else {
        return Err(format!(
            "No operation for {method} {url} in the OpenAPI spec"
        ));
    };
    let op_name = format!("{} {}", m.to_ascii_uppercase(), tpl);
    let mut report = ContractReport {
        operation: op_name,
        status,
        status_checked: false,
        schema_checked: false,
        violations: Vec::new(),
        notes: Vec::new(),
    };
    let responses = op.get("responses").and_then(|r| r.as_object());
    let Some(responses) = responses else {
        report
            .notes
            .push("operation has no responses section".into());
        return Ok(report);
    };
    let key_exact = status.to_string();
    let key_class = format!("{}XX", status / 100);
    let documented = responses.contains_key(&key_exact)
        || responses.contains_key(&key_class)
        || responses.contains_key("default");
    report.status_checked = documented;
    if !documented {
        report.violations.push(format!(
            "status {status} is not documented (got none of {key_exact}/{key_class}/default)"
        ));
    }
    let Some((schema, _)) = schema_of_response(&doc, op, status) else {
        return Ok(report);
    };
    let trimmed = body.trim();
    if trimmed.is_empty() {
        report
            .violations
            .push("response body is empty but the spec defines a schema".into());
        return Ok(report);
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(v) => {
            report.schema_checked = true;
            validate_schema(&doc, schema, &v, "$", &mut report.violations);
        }
        Err(_) => {
            let schema = resolve_ref(&doc, schema);
            let ty = schema.get("type").and_then(|t| t.as_str()).unwrap_or("");
            if ty == "object" || ty == "array" || schema.get("properties").is_some() {
                report
                    .violations
                    .push("response body is not valid JSON but the schema expects JSON".into());
            } else {
                report
                    .notes
                    .push("response body is not JSON; schema not validated".into());
            }
        }
    }
    Ok(report)
}

/// Build a sample JSON value from a schema (examples/default/enum win, else synthesize).
pub fn sample_from_schema(doc: &Value, schema: &Value) -> Value {
    sample_from_schema_depth(doc, schema, 0)
}

fn sample_from_schema_depth(doc: &Value, schema: &Value, depth: usize) -> Value {
    if depth > 8 {
        return Value::Null;
    }
    let schema = resolve_ref(doc, schema);
    let Some(obj) = schema.as_object() else {
        return Value::Null;
    };
    if let Some(ex) = obj.get("example") {
        return ex.clone();
    }
    if let Some(ex) = obj.get("examples") {
        if let Some(arr) = ex.as_array() {
            if let Some(first) = arr.first() {
                return first.clone();
            }
        }
    }
    if let Some(default) = obj.get("default") {
        return default.clone();
    }
    if let Some(Value::Array(list)) = obj.get("enum") {
        if let Some(first) = list.first() {
            return first.clone();
        }
    }
    if let Some(list) = obj
        .get("oneOf")
        .or_else(|| obj.get("anyOf"))
        .and_then(|a| a.as_array())
    {
        if let Some(first) = list.first() {
            return sample_from_schema_depth(doc, first, depth + 1);
        }
    }
    if let Some(all) = obj.get("allOf").and_then(|a| a.as_array()) {
        let mut merged = serde_json::Map::new();
        for sub in all {
            if let Value::Object(m) = sample_from_schema_depth(doc, sub, depth + 1) {
                for (k, v) in m {
                    merged.insert(k, v);
                }
            }
        }
        return Value::Object(merged);
    }
    let ty =
        obj.get("type")
            .and_then(|t| t.as_str())
            .unwrap_or(if obj.contains_key("properties") {
                "object"
            } else {
                "string"
            });
    match ty {
        "object" => {
            let mut map = serde_json::Map::new();
            if let Some(Value::Object(props)) = obj.get("properties") {
                for (k, ps) in props {
                    map.insert(k.clone(), sample_from_schema_depth(doc, ps, depth + 1));
                }
            }
            Value::Object(map)
        }
        "array" => {
            let item = obj
                .get("items")
                .map(|it| sample_from_schema_depth(doc, it, depth + 1))
                .unwrap_or(Value::String("sample".into()));
            Value::Array(vec![item])
        }
        "integer" => Value::from(1),
        "number" => Value::from(1.5),
        "boolean" => Value::Bool(true),
        "string" => match obj.get("format").and_then(|f| f.as_str()).unwrap_or("") {
            "date-time" => Value::String("2026-01-01T00:00:00Z".into()),
            "date" => Value::String("2026-01-01".into()),
            "uuid" => Value::String("00000000-0000-0000-0000-000000000000".into()),
            "email" => Value::String("user@example.com".into()),
            _ => Value::String("sample".into()),
        },
        _ => Value::Null,
    }
}

/// Extract mockable operations from an OpenAPI/Swagger document.
pub fn spec_operations(spec_text: &str) -> Result<Vec<SpecOperation>, String> {
    let doc = parse_doc(spec_text)?;
    let Some(paths) = doc.get("paths").and_then(|p| p.as_object()) else {
        return Err("OpenAPI document has no paths".into());
    };
    let methods = ["get", "post", "put", "patch", "delete", "head", "options"];
    let mut out = Vec::new();
    for (tpl, item) in paths {
        for m in methods {
            let Some(op) = item.get(m) else { continue };
            let responses = op.get("responses").and_then(|r| r.as_object());
            let (status, resp_node) = if let Some(responses) = responses {
                let pick = responses
                    .iter()
                    .find(|(k, _)| k.starts_with('2'))
                    .or_else(|| responses.get_key_value("default"));
                match pick {
                    Some((k, v)) => (k.parse::<u16>().unwrap_or(200), resolve_ref(&doc, v)),
                    None => (200, &Value::Null),
                }
            } else {
                (200, &Value::Null)
            };
            let mut content_type = "application/json".to_string();
            let mut body_value: Option<Value> = None;
            if let Some(content) = resp_node.get("content").and_then(|c| c.as_object()) {
                if let Some((ct, media)) = content
                    .iter()
                    .find(|(ct, _)| ct.contains("json"))
                    .or_else(|| content.iter().next())
                {
                    content_type = ct.clone();
                    if let Some(ex) = media.get("example") {
                        body_value = Some(ex.clone());
                    } else if let Some(examples) = media.get("examples") {
                        if let Some(first) = examples.as_object().and_then(|o| o.values().next()) {
                            body_value = first.get("value").cloned();
                        }
                    } else if let Some(schema) = media.get("schema") {
                        body_value = Some(sample_from_schema(&doc, schema));
                    }
                }
            } else if let Some(schema) = resp_node.get("schema") {
                body_value = Some(sample_from_schema(&doc, schema));
            } else if let Some(examples) = resp_node.get("examples").and_then(|e| e.as_object()) {
                if let Some((ct, ex)) = examples.iter().next() {
                    content_type = ct.clone();
                    body_value = Some(ex.clone());
                }
            }
            let body = match body_value {
                Some(v) if content_type.contains("json") => {
                    serde_json::to_string(&v).unwrap_or_else(|_| "{}".into())
                }
                Some(Value::String(s)) => s,
                Some(v) => v.to_string(),
                None => String::new(),
            };
            out.push(SpecOperation {
                method: m.to_ascii_uppercase(),
                path: tpl.clone(),
                status: if status == 0 { 200 } else { status },
                content_type,
                body,
            });
        }
    }
    if out.is_empty() {
        return Err("OpenAPI document defines no operations".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = r##"{
      "openapi": "3.0.3",
      "info": {"title": "Demo", "version": "1"},
      "paths": {
        "/users/{id}": {
          "get": {
            "responses": {
              "200": {
                "description": "ok",
                "content": {
                  "application/json": {
                    "schema": {"$ref": "#/components/schemas/User"}
                  }
                }
              },
              "404": {"description": "missing"}
            }
          },
          "post": {
            "responses": {
              "201": {
                "description": "created",
                "content": {
                  "application/json": {"schema": {"type": "object", "properties": {"id": {"type": "integer"}}, "required": ["id"]}}
                }
              }
            }
          }
        }
      },
      "components": {
        "schemas": {
          "User": {
            "type": "object",
            "required": ["id", "name", "roles"],
            "additionalProperties": false,
            "properties": {
              "id": {"type": "integer"},
              "name": {"type": "string"},
              "age": {"type": "integer", "nullable": true},
              "roles": {"type": "array", "items": {"type": "string"}},
              "status": {"type": "string", "enum": ["active", "disabled"]}
            }
          }
        }
      }
    }"##;

    #[test]
    fn validates_matching_response_and_reports_violations() {
        let ok = validate_response(
            SPEC,
            "GET",
            "https://api.test/users/42?x=1",
            200,
            r#"{"id":42,"name":"Ada","roles":["admin"],"age":null,"status":"active"}"#,
        )
        .unwrap();
        assert!(ok.ok(), "{}", ok.to_text());
        assert!(ok.status_checked && ok.schema_checked);
        assert_eq!(ok.operation, "GET /users/{id}");
        assert!(ok.to_text().contains("CONTRACT PASS"));

        let bad = validate_response(
            SPEC,
            "GET",
            "https://api.test/users/42",
            200,
            r#"{"id":"x","roles":[1],"status":"weird","extra":true}"#,
        )
        .unwrap();
        assert!(!bad.ok());
        let text = bad.to_text();
        assert!(text.contains("CONTRACT FAIL"), "{text}");
        assert!(text.contains("expected type integer, got string"), "{text}");
        assert!(
            text.contains("$.roles[0]: expected type string, got integer"),
            "{text}"
        );
        assert!(text.contains("required property missing"), "{text}");
        assert!(text.contains("not in enum"), "{text}");
        assert!(text.contains("additional property not allowed"), "{text}");
    }

    #[test]
    fn undocumented_status_and_missing_operation() {
        let rep = validate_response(SPEC, "GET", "/users/1", 500, "{}").unwrap();
        assert!(!rep.ok());
        assert!(rep
            .violations
            .iter()
            .any(|v| v.contains("status 500 is not documented")));
        let err = validate_response(SPEC, "GET", "/nope", 200, "{}").unwrap_err();
        assert!(err.contains("No operation"), "{err}");
        let empty = parse_doc("  ").unwrap_err();
        assert!(empty.contains("empty"), "{empty}");
    }

    #[test]
    fn yaml_spec_and_spec_operations_with_samples() {
        let yaml = "openapi: 3.0.3\ninfo:\n  title: Y\n  version: '1'\npaths:\n  /ping:\n    get:\n      responses:\n        '200':\n          description: ok\n          content:\n            application/json:\n              schema:\n                type: object\n                properties:\n                  pong:\n                    type: boolean\n";
        let ops = spec_operations(yaml).unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].method, "GET");
        assert_eq!(ops[0].path, "/ping");
        assert_eq!(ops[0].status, 200);
        assert_eq!(ops[0].body, r#"{"pong":true}"#);
        assert_eq!(ops[0].content_type, "application/json");

        let ops2 = spec_operations(SPEC).unwrap();
        let get = ops2.iter().find(|o| o.method == "GET").unwrap();
        let sample: Value = serde_json::from_str(&get.body).unwrap();
        assert_eq!(sample["id"], 1);
        assert_eq!(sample["name"], "sample");
        assert!(sample["roles"].is_array());
        let post = ops2.iter().find(|o| o.method == "POST").unwrap();
        assert_eq!(post.status, 201);
        assert_eq!(post.body, r#"{"id":1}"#);
    }

    #[test]
    fn swagger2_schema_and_refs() {
        let swagger = r##"{
          "swagger": "2.0",
          "info": {"title": "S", "version": "1"},
          "paths": {"/items": {"get": {"responses": {"200": {"description": "ok", "schema": {"$ref": "#/definitions/Item"}}}}}},
          "definitions": {"Item": {"type": "object", "required": ["id"], "properties": {"id": {"type": "integer"}, "tags": {"type": "array", "items": {"type": "string"}}}}}
        }"##;
        let ok = validate_response(
            swagger,
            "get",
            "http://x/items",
            200,
            r#"{"id":1,"tags":["a"]}"#,
        )
        .unwrap();
        assert!(ok.ok(), "{}", ok.to_text());
        let bad = validate_response(swagger, "GET", "/items", 200, r#"{"tags":"nope"}"#).unwrap();
        assert!(bad
            .violations
            .iter()
            .any(|v| v.contains("required property missing")));
        assert!(bad
            .violations
            .iter()
            .any(|v| v.contains("expected type array")));
    }
}
