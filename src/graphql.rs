//! GraphQL introspection: query, parse the __schema response into operations/types,
//! render readable text and generate query/mutation skeletons with variables.

use serde_json::{json, Value};

pub const INTROSPECTION_QUERY: &str = r#"query IntrospectionQuery {
  __schema {
    queryType { name }
    mutationType { name }
    subscriptionType { name }
    types {
      kind
      name
      description
      fields {
        name
        description
        args { name description type { ...TypeRef } }
        type { ...TypeRef }
      }
      inputFields { name description type { ...TypeRef } }
      enumValues { name description }
    }
  }
}
fragment TypeRef on __Type {
  kind
  name
  ofType { kind name ofType { kind name ofType { kind name ofType { kind name } } } }
}"#;

#[derive(Clone, Debug, PartialEq)]
pub struct GqlArg {
    pub name: String,
    pub type_name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GqlField {
    pub name: String,
    pub description: String,
    pub args: Vec<GqlArg>,
    pub type_name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GqlKind {
    pub name: String,
    pub kind: String,
    pub description: String,
    /// fields (or input fields) as (name, type)
    pub fields: Vec<(String, String)>,
    pub enum_values: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GqlSchema {
    pub query_type: String,
    pub mutation_type: Option<String>,
    pub subscription_type: Option<String>,
    pub queries: Vec<GqlField>,
    pub mutations: Vec<GqlField>,
    pub kinds: Vec<GqlKind>,
}

/// Build the JSON request body for an introspection query.
pub fn introspection_body() -> String {
    json!({ "query": INTROSPECTION_QUERY }).to_string()
}

/// Render a `__Type` reference (handles NON_NULL / LIST wrappers).
pub fn type_ref_string(v: &Value) -> String {
    match v.get("kind").and_then(|k| k.as_str()) {
        Some("NON_NULL") => {
            let inner = v.get("ofType").map(type_ref_string).unwrap_or_default();
            format!("{inner}!")
        }
        Some("LIST") => {
            let inner = v.get("ofType").map(type_ref_string).unwrap_or_default();
            format!("[{inner}]")
        }
        _ => v
            .get("name")
            .and_then(|n| n.as_str())
            .unwrap_or("Unknown")
            .to_string(),
    }
}

/// Base named type (strips `!`, `[]`).
pub fn base_type(t: &str) -> &str {
    t.trim_matches(|c| c == '!' || c == '[' || c == ']')
}

fn clean_desc(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn fields_from_type(v: &Value) -> Vec<GqlField> {
    let mut out = Vec::new();
    if let Some(arr) = v.get("fields").and_then(|f| f.as_array()) {
        for f in arr {
            let name = f
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string();
            if name.is_empty() {
                continue;
            }
            let args = f
                .get("args")
                .and_then(|a| a.as_array())
                .map(|args| {
                    args.iter()
                        .map(|a| GqlArg {
                            name: a
                                .get("name")
                                .and_then(|n| n.as_str())
                                .unwrap_or("")
                                .to_string(),
                            type_name: a.get("type").map(type_ref_string).unwrap_or_default(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            out.push(GqlField {
                name,
                description: clean_desc(
                    f.get("description").and_then(|d| d.as_str()).unwrap_or(""),
                ),
                args,
                type_name: f.get("type").map(type_ref_string).unwrap_or_default(),
            });
        }
    }
    out
}

/// Parse a GraphQL response to the introspection query.
pub fn parse_introspection(json: &Value) -> Result<GqlSchema, String> {
    if let Some(errors) = json.get("errors").and_then(|e| e.as_array()) {
        if let Some(first) = errors.first() {
            let msg = first
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("unknown error");
            return Err(format!("GraphQL error: {msg}"));
        }
    }
    let schema_val = json.get("data").and_then(|d| d.get("__schema")).ok_or(
        "Response has no data.__schema — is this a GraphQL endpoint with introspection enabled?",
    )?;
    let query_type = schema_val
        .get("queryType")
        .and_then(|q| q.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("Query")
        .to_string();
    let mutation_type = schema_val
        .get("mutationType")
        .and_then(|q| q.get("name"))
        .and_then(|n| n.as_str())
        .map(|s| s.to_string());
    let subscription_type = schema_val
        .get("subscriptionType")
        .and_then(|q| q.get("name"))
        .and_then(|n| n.as_str())
        .map(|s| s.to_string());

    let mut queries = Vec::new();
    let mut mutations = Vec::new();
    let mut kinds: Vec<GqlKind> = Vec::new();

    if let Some(types) = schema_val.get("types").and_then(|t| t.as_array()) {
        for t in types {
            let name = t
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string();
            let kind = t
                .get("kind")
                .and_then(|k| k.as_str())
                .unwrap_or("")
                .to_string();
            if name.is_empty() || name.starts_with("__") {
                continue;
            }
            if name == query_type && kind == "OBJECT" {
                queries = fields_from_type(t);
            } else if Some(&name) == mutation_type.as_ref() {
                mutations = fields_from_type(t);
            }
            match kind.as_str() {
                "OBJECT" | "INTERFACE" => {
                    let fields = fields_from_type(t)
                        .into_iter()
                        .map(|f| {
                            let args = if f.args.is_empty() {
                                String::new()
                            } else {
                                format!(
                                    "({})",
                                    f.args
                                        .iter()
                                        .map(|a| format!("{}: {}", a.name, a.type_name))
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                )
                            };
                            (format!("{}{}", f.name, args), f.type_name)
                        })
                        .collect();
                    kinds.push(GqlKind {
                        name,
                        kind,
                        description: clean_desc(
                            t.get("description").and_then(|d| d.as_str()).unwrap_or(""),
                        ),
                        fields,
                        enum_values: Vec::new(),
                    });
                }
                "INPUT_OBJECT" => {
                    let fields = t
                        .get("inputFields")
                        .and_then(|f| f.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|f| {
                                    (
                                        f.get("name")
                                            .and_then(|n| n.as_str())
                                            .unwrap_or("")
                                            .to_string(),
                                        f.get("type").map(type_ref_string).unwrap_or_default(),
                                    )
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    kinds.push(GqlKind {
                        name,
                        kind,
                        description: clean_desc(
                            t.get("description").and_then(|d| d.as_str()).unwrap_or(""),
                        ),
                        fields,
                        enum_values: Vec::new(),
                    });
                }
                "ENUM" => {
                    let values = t
                        .get("enumValues")
                        .and_then(|e| e.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| {
                                    v.get("name")
                                        .and_then(|n| n.as_str())
                                        .map(|s| s.to_string())
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    kinds.push(GqlKind {
                        name,
                        kind,
                        description: clean_desc(
                            t.get("description").and_then(|d| d.as_str()).unwrap_or(""),
                        ),
                        fields: Vec::new(),
                        enum_values: values,
                    });
                }
                _ => {}
            }
        }
    }

    Ok(GqlSchema {
        query_type,
        mutation_type,
        subscription_type,
        queries,
        mutations,
        kinds,
    })
}

fn field_line(f: &GqlField) -> String {
    let args = if f.args.is_empty() {
        String::new()
    } else {
        format!(
            "({})",
            f.args
                .iter()
                .map(|a| format!("{}: {}", a.name, a.type_name))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    format!("{}{}: {}", f.name, args, f.type_name)
}

/// Human-readable schema summary (used in the introspection modal text view).
pub fn schema_to_text(s: &GqlSchema) -> String {
    let mut out = String::new();
    out.push_str(&format!("query root: {}\n", s.query_type));
    if let Some(m) = &s.mutation_type {
        out.push_str(&format!("mutation root: {m}\n"));
    }
    if let Some(sub) = &s.subscription_type {
        out.push_str(&format!(
            "subscription root: {sub} (not executed by the HTTP client)\n"
        ));
    }
    out.push_str(&format!("\n# QUERIES ({})\n", s.queries.len()));
    for f in &s.queries {
        out.push_str(&format!("  {}\n", field_line(f)));
        if !f.description.is_empty() {
            out.push_str(&format!("      {}\n", f.description));
        }
    }
    if !s.mutations.is_empty() {
        out.push_str(&format!("\n# MUTATIONS ({})\n", s.mutations.len()));
        for f in &s.mutations {
            out.push_str(&format!("  {}\n", field_line(f)));
            if !f.description.is_empty() {
                out.push_str(&format!("      {}\n", f.description));
            }
        }
    }
    out.push_str(&format!("\n# TYPES ({})\n", s.kinds.len()));
    for k in &s.kinds {
        out.push_str(&format!("{} {} \n", k.kind.to_lowercase(), k.name));
        if !k.enum_values.is_empty() {
            out.push_str(&format!("  = {}\n", k.enum_values.join(" | ")));
        }
        for (n, t) in &k.fields {
            out.push_str(&format!("  {n}: {t}\n"));
        }
    }
    out
}

fn is_scalar(name: &str) -> bool {
    matches!(
        name,
        "String" | "Int" | "Float" | "Boolean" | "ID" | "DateTime" | "Date" | "JSON"
    )
}

fn sample_value(t: &str) -> Value {
    let base = base_type(t);
    if t.ends_with('!') {
        return sample_value(base);
    }
    if t.starts_with('[') {
        return json!([]);
    }
    match base {
        "Int" => json!(0),
        "Float" => json!(0.0),
        "Boolean" => json!(false),
        "ID" | "String" | "DateTime" | "Date" | "JSON" => json!(""),
        _ => json!({}),
    }
}

/// Pick scalar leaf fields for a selection set of the given object type.
fn selection_for(schema: &GqlSchema, type_name: &str, depth: usize) -> Vec<String> {
    let base = base_type(type_name);
    if is_scalar(base) {
        return Vec::new();
    }
    let Some(kind) = schema.kinds.iter().find(|k| k.name == base) else {
        return Vec::new();
    };
    if kind.kind == "ENUM" {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for (name, t) in &kind.fields {
        let fname = name.split('(').next().unwrap_or(name);
        if is_scalar(base_type(t)) {
            out.push(fname.to_string());
            if out.len() >= 8 {
                break;
            }
        } else if depth == 0 {
            let nested = selection_for(schema, t, depth + 1);
            if !nested.is_empty() {
                out.push(format!("{fname} {{ {} }}", nested.join(" ")));
                if out.len() >= 6 {
                    break;
                }
            }
        }
    }
    if out.is_empty() {
        out.push("__typename".to_string());
    }
    out
}

/// Generate a runnable operation for a query/mutation field and its variables JSON.
/// Returns `(operation_text, variables_json)`.
pub fn operation_skeleton(
    schema: &GqlSchema,
    field: &GqlField,
    is_mutation: bool,
) -> (String, String) {
    let op_kw = if is_mutation { "mutation" } else { "query" };
    let mut var_defs = Vec::new();
    let mut call_args = Vec::new();
    let mut vars = serde_json::Map::new();
    for a in &field.args {
        let safe_name = a
            .name
            .replace(|c: char| !c.is_ascii_alphanumeric() && c != '_', "_");
        var_defs.push(format!("${safe_name}: {}", a.type_name));
        call_args.push(format!("{0}: ${1}", a.name, safe_name));
        vars.insert(a.name.clone(), sample_value(&a.type_name));
    }
    let selection = selection_for(schema, &field.type_name, 0);
    let op_name = format!(
        "{}{}",
        if is_mutation { "Mutation" } else { "Query" },
        field
            .name
            .split(['_', '-'])
            .map(|w| {
                let mut ch = w.chars();
                match ch.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + ch.as_str(),
                    None => String::new(),
                }
            })
            .collect::<String>()
    );
    let mut q = String::new();
    if var_defs.is_empty() {
        q.push_str(&format!("{op_kw} {op_name} {{\n"));
        q.push_str(&format!("  {0}", field.name));
    } else {
        q.push_str(&format!("{op_kw} {op_name}({}) {{\n", var_defs.join(", ")));
        q.push_str(&format!("  {}({})", field.name, call_args.join(", ")));
    }
    if selection.is_empty() {
        q.push_str("\n}\n");
    } else {
        q.push_str(" {\n");
        for line in selection {
            q.push_str(&format!("    {line}\n"));
        }
        q.push_str("  }\n}\n");
    }
    let vars_json =
        serde_json::to_string_pretty(&Value::Object(vars)).unwrap_or_else(|_| "{}".into());
    (q, vars_json)
}

/// Find an operation by name (query or mutation).
pub fn find_field<'a>(
    schema: &'a GqlSchema,
    name: &str,
    is_mutation: bool,
) -> Option<&'a GqlField> {
    let list = if is_mutation {
        &schema.mutations
    } else {
        &schema.queries
    };
    list.iter().find(|f| f.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_response() -> Value {
        json!({
            "data": { "__schema": {
                "queryType": { "name": "Query" },
                "mutationType": { "name": "Mutation" },
                "subscriptionType": null,
                "types": [
                    { "kind": "OBJECT", "name": "Query", "description": "Root queries", "fields": [
                        { "name": "country", "description": "Get a country",
                          "args": [
                            { "name": "code", "description": null,
                              "type": { "kind": "NON_NULL", "name": null, "ofType": { "kind": "SCALAR", "name": "ID", "ofType": null } } }
                          ],
                          "type": { "kind": "OBJECT", "name": "Country", "ofType": null } },
                        { "name": "countries", "description": null, "args": [],
                          "type": { "kind": "NON_NULL", "name": null, "ofType": { "kind": "LIST", "name": null, "ofType": { "kind": "NON_NULL", "name": null, "ofType": { "kind": "OBJECT", "name": "Country", "ofType": null } } } } }
                    ] },
                    { "kind": "OBJECT", "name": "Mutation", "fields": [
                        { "name": "addTodo", "args": [ { "name": "input", "type": { "kind": "NON_NULL", "name": null, "ofType": { "kind": "INPUT_OBJECT", "name": "TodoInput", "ofType": null } } } ],
                          "type": { "kind": "OBJECT", "name": "Todo", "ofType": null } }
                    ] },
                    { "kind": "OBJECT", "name": "Country", "fields": [
                        { "name": "code", "args": [], "type": { "kind": "NON_NULL", "name": null, "ofType": { "kind": "SCALAR", "name": "ID", "ofType": null } } },
                        { "name": "name", "args": [], "type": { "kind": "SCALAR", "name": "String", "ofType": null } },
                        { "name": "continent", "args": [], "type": { "kind": "OBJECT", "name": "Continent", "ofType": null } }
                    ] },
                    { "kind": "OBJECT", "name": "Continent", "fields": [
                        { "name": "name", "args": [], "type": { "kind": "SCALAR", "name": "String", "ofType": null } }
                    ] },
                    { "kind": "OBJECT", "name": "Todo", "fields": [
                        { "name": "id", "args": [], "type": { "kind": "NON_NULL", "name": null, "ofType": { "kind": "SCALAR", "name": "ID", "ofType": null } } },
                        { "name": "title", "args": [], "type": { "kind": "SCALAR", "name": "String", "ofType": null } }
                    ] },
                    { "kind": "INPUT_OBJECT", "name": "TodoInput", "inputFields": [
                        { "name": "title", "type": { "kind": "NON_NULL", "name": null, "ofType": { "kind": "SCALAR", "name": "String", "ofType": null } } }
                    ] },
                    { "kind": "ENUM", "name": "Role", "enumValues": [ { "name": "ADMIN" }, { "name": "USER" } ] },
                    { "kind": "SCALAR", "name": "String" },
                    { "kind": "OBJECT", "name": "__Type", "fields": [] }
                ]
            } }
        })
    }

    #[test]
    fn parses_introspection_schema() {
        let s = parse_introspection(&sample_response()).unwrap();
        assert_eq!(s.query_type, "Query");
        assert_eq!(s.mutation_type.as_deref(), Some("Mutation"));
        assert_eq!(s.queries.len(), 2);
        let country = &s.queries[0];
        assert_eq!(country.name, "country");
        assert_eq!(country.type_name, "Country");
        assert_eq!(
            country.args,
            vec![GqlArg {
                name: "code".into(),
                type_name: "ID!".into()
            }]
        );
        assert_eq!(s.queries[1].type_name, "[Country!]!");
        assert_eq!(s.mutations.len(), 1);
        assert_eq!(s.mutations[0].args[0].type_name, "TodoInput!");
        // internal __Type is skipped; kinds include objects, input object and enum
        assert!(s.kinds.iter().all(|k| !k.name.starts_with("__")));
        let input = s.kinds.iter().find(|k| k.name == "TodoInput").unwrap();
        assert_eq!(input.kind, "INPUT_OBJECT");
        assert_eq!(
            input.fields,
            vec![("title".to_string(), "String!".to_string())]
        );
        let role = s.kinds.iter().find(|k| k.name == "Role").unwrap();
        assert_eq!(
            role.enum_values,
            vec!["ADMIN".to_string(), "USER".to_string()]
        );
    }

    #[test]
    fn introspection_errors_are_reported() {
        let e =
            parse_introspection(&json!({ "errors": [ { "message": "introspection disabled" } ] }))
                .unwrap_err();
        assert!(e.contains("introspection disabled"), "{e}");
        let e2 = parse_introspection(&json!({ "data": {} })).unwrap_err();
        assert!(e2.contains("__schema"), "{e2}");
    }

    #[test]
    fn skeleton_includes_args_variables_and_nested_selection() {
        let s = parse_introspection(&sample_response()).unwrap();
        let f = find_field(&s, "country", false).unwrap();
        let (q, vars) = operation_skeleton(&s, f, false);
        assert!(q.starts_with("query QueryCountry($code: ID!) {"), "{q}");
        assert!(q.contains("country(code: $code) {"), "{q}");
        assert!(q.contains("code\n"), "{q}");
        assert!(q.contains("continent { name }"), "{q}");
        let v: Value = serde_json::from_str(&vars).unwrap();
        assert_eq!(v["code"], json!(""));
    }

    #[test]
    fn skeleton_for_mutation_and_no_args() {
        let s = parse_introspection(&sample_response()).unwrap();
        let m = find_field(&s, "addTodo", true).unwrap();
        let (q, vars) = operation_skeleton(&s, m, true);
        assert!(
            q.starts_with("mutation MutationAddTodo($input: TodoInput!) {"),
            "{q}"
        );
        assert!(
            q.contains("addTodo(input: $input) {\n    id\n    title\n  }"),
            "{q}"
        );
        let v: Value = serde_json::from_str(&vars).unwrap();
        assert_eq!(v["input"], json!({}));
        let list = find_field(&s, "countries", false).unwrap();
        let (q2, _) = operation_skeleton(&s, list, false);
        assert!(
            q2.starts_with("query QueryCountries {\n  countries {"),
            "{q2}"
        );
    }

    #[test]
    fn type_ref_and_text() {
        let t = json!({"kind":"NON_NULL","name":null,"ofType":{"kind":"LIST","name":null,"ofType":{"kind":"SCALAR","name":"String","ofType":null}}});
        assert_eq!(type_ref_string(&t), "[String]!");
        assert_eq!(base_type("[String]!"), "String");
        let s = parse_introspection(&sample_response()).unwrap();
        let text = schema_to_text(&s);
        assert!(text.contains("# QUERIES (2)"));
        assert!(text.contains("country(code: ID!): Country"));
        assert!(text.contains("enum Role"));
    }
}
