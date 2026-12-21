//! Code snippet generation from a prepared request (curl, JS, Python, Go, Rust, PHP, Java, C#, Ruby, Swift, Kotlin).

use crate::http::{PreparedBody, PreparedRequest};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SnippetLang {
    Curl,
    JavaScript,
    Python,
    Go,
    Rust,
    Php,
    Java,
    CSharp,
    Ruby,
    Swift,
    Kotlin,
}

impl SnippetLang {
    pub const ALL: [SnippetLang; 11] = [
        SnippetLang::Curl,
        SnippetLang::JavaScript,
        SnippetLang::Python,
        SnippetLang::Go,
        SnippetLang::Rust,
        SnippetLang::Php,
        SnippetLang::Java,
        SnippetLang::CSharp,
        SnippetLang::Ruby,
        SnippetLang::Swift,
        SnippetLang::Kotlin,
    ];
    pub fn label(&self) -> &'static str {
        match self {
            SnippetLang::Curl => "cURL",
            SnippetLang::JavaScript => "JavaScript (fetch)",
            SnippetLang::Python => "Python (requests)",
            SnippetLang::Go => "Go (net/http)",
            SnippetLang::Rust => "Rust (reqwest)",
            SnippetLang::Php => "PHP (cURL)",
            SnippetLang::Java => "Java (HttpClient)",
            SnippetLang::CSharp => "C# (HttpClient)",
            SnippetLang::Ruby => "Ruby (Net::HTTP)",
            SnippetLang::Swift => "Swift (URLSession)",
            SnippetLang::Kotlin => "Kotlin (HttpClient)",
        }
    }
}

fn body_text(req: &PreparedRequest) -> Option<String> {
    match &req.body {
        PreparedBody::None => None,
        PreparedBody::Bytes(b) if b.is_empty() => None,
        PreparedBody::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
        PreparedBody::Multipart(_) => None,
    }
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn py_str(s: &str) -> String {
    format!("{s:?}")
}

fn go_str(s: &str) -> String {
    format!("{s:?}")
}

fn rb_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '#' => out.push_str("\\#"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn curl(req: &PreparedRequest) -> String {
    let mut out = format!("curl -X {} {}", req.method, sh_quote(&req.url));
    for (k, v) in &req.headers {
        out.push_str(&format!(" \\\n  -H {}", sh_quote(&format!("{k}: {v}"))));
    }
    match &req.body {
        PreparedBody::None => {}
        PreparedBody::Bytes(b) if b.is_empty() => {}
        PreparedBody::Bytes(b) => {
            out.push_str(&format!(
                " \\\n  --data-raw {}",
                sh_quote(&String::from_utf8_lossy(b))
            ));
        }
        PreparedBody::Multipart(parts) => {
            for p in parts {
                if let Some((filename, _)) = &p.file {
                    let ct = p
                        .content_type
                        .as_ref()
                        .map(|c| format!(";type={c}"))
                        .unwrap_or_default();
                    out.push_str(&format!(
                        " \\\n  -F {}",
                        sh_quote(&format!(
                            "{}=@{};filename={}{ct}",
                            p.name, filename, filename
                        ))
                    ));
                } else if let Some(text) = &p.text {
                    out.push_str(&format!(
                        " \\\n  -F {}",
                        sh_quote(&format!("{}={text}", p.name))
                    ));
                }
            }
        }
    }
    out
}

pub fn snippet(lang: SnippetLang, req: &PreparedRequest) -> String {
    match lang {
        SnippetLang::Curl => curl(req),
        SnippetLang::JavaScript => {
            let mut hdrs = String::new();
            for (i, (k, v)) in req.headers.iter().enumerate() {
                if i > 0 {
                    hdrs.push_str(",\n");
                }
                hdrs.push_str(&format!("    {}: {}", py_str(k), py_str(v)));
            }
            let body = match body_text(req) {
                Some(b) => format!(",\n  body: {}", py_str(&b)),
                None => String::new(),
            };
            format!(
                "const res = await fetch({}, {{\n  method: {},\n  headers: {{\n{}\n  }}{}\n}});\nconst data = await res.json();\nconsole.log(data);",
                py_str(&req.url),
                py_str(&req.method),
                hdrs,
                body
            )
        }
        SnippetLang::Python => {
            let mut hdrs = String::new();
            for (k, v) in &req.headers {
                hdrs.push_str(&format!("    {}: {},\n", py_str(k), py_str(v)));
            }
            let body_line = match body_text(req) {
                Some(b) => format!("\ndata = {}\n", py_str(&b)),
                None => "\ndata = None\n".to_string(),
            };
            format!(
                "import requests\n\nurl = {}\nheaders = {{\n{}}}\n{}response = requests.request({}, url, headers=headers, data=data.encode(\"utf-8\") if data else None)\nprint(response.status_code)\nprint(response.text)\n",
                py_str(&req.url),
                hdrs,
                body_line,
                py_str(&req.method)
            )
        }
        SnippetLang::Go => {
            let body_expr = match body_text(req) {
                Some(b) => format!("strings.NewReader({})", go_str(&b)),
                None => "nil".to_string(),
            };
            let mut hdrs = String::new();
            for (k, v) in &req.headers {
                hdrs.push_str(&format!("\treq.Header.Set({}, {})\n", go_str(k), go_str(v)));
            }
            format!(
                "package main\n\nimport (\n\t\"fmt\"\n\t\"io\"\n\t\"net/http\"\n\t\"strings\"\n)\n\nfunc main() {{\n\turl := {}\n\treq, err := http.NewRequest({}, url, {})\n\tif err != nil {{\n\t\tpanic(err)\n\t}}\n{} \tres, err := http.DefaultClient.Do(req)\n\tif err != nil {{\n\t\tpanic(err)\n\t}}\n\tdefer res.Body.Close()\n\tbody, _ := io.ReadAll(res.Body)\n\tfmt.Println(res.Status)\n\tfmt.Println(string(body))\n}}\n",
                go_str(&req.url),
                go_str(&req.method),
                body_expr,
                hdrs
            )
        }
        SnippetLang::Rust => {
            let mut chain = format!(
                "let client = reqwest::blocking::Client::new();\nlet res = client\n    .request(reqwest::Method::from_bytes(b\"{}\")?, \"{}\")",
                req.method, req.url
            );
            for (k, v) in &req.headers {
                chain.push_str(&format!("\n    .header({:?}, {:?})", k, v));
            }
            if let Some(b) = body_text(req) {
                chain.push_str(&format!("\n    .body({b:?})"));
            }
            format!("{chain}\n    .send()?;\nprintln!(\"{{}}\", res.status());\nprintln!(\"{{}}\", res.text()?);\n")
        }
        SnippetLang::Php => {
            let mut hdrs = Vec::new();
            for (k, v) in &req.headers {
                hdrs.push(format!("{k}: {v}"));
            }
            let hdr_list = format!(
                "[{}]",
                hdrs.iter()
                    .map(|h| py_str(h))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            format!(
                "<?php\n$ch = curl_init();\ncurl_setopt($ch, CURLOPT_URL, {});\ncurl_setopt($ch, CURLOPT_CUSTOMREQUEST, {});\ncurl_setopt($ch, CURLOPT_HTTPHEADER, {});\ncurl_setopt($ch, CURLOPT_RETURNTRANSFER, true);\n$response = curl_exec($ch);\ncurl_close($ch);\necho $response;\n",
                py_str(&req.url),
                py_str(&req.method),
                hdr_list
            )
        }
        SnippetLang::Java => {
            let body_expr = match body_text(req) {
                Some(b) => format!("HttpRequest.BodyPublishers.ofString({})", py_str(&b)),
                None => "HttpRequest.BodyPublishers.noBody()".to_string(),
            };
            let mut hdrs = String::new();
            for (k, v) in &req.headers {
                hdrs.push_str(&format!(
                    "\n            .header({}, {})",
                    py_str(k),
                    py_str(v)
                ));
            }
            format!(
                "import java.net.URI;\nimport java.net.http.*;\n\npublic class Main {{\n    public static void main(String[] args) throws Exception {{\n        HttpClient client = HttpClient.newHttpClient();\n        HttpRequest request = HttpRequest.newBuilder()\n            .uri(URI.create({}))\n            .method({}, {}){}\n            .build();\n        HttpResponse<String> response = client.send(request, HttpResponse.BodyHandlers.ofString());\n        System.out.println(response.statusCode());\n        System.out.println(response.body());\n    }}\n}}\n",
                py_str(&req.url),
                py_str(&req.method),
                body_expr,
                hdrs
            )
        }
        SnippetLang::CSharp => {
            let mut hdrs = String::new();
            for (k, v) in &req.headers {
                hdrs.push_str(&format!(
                    "\n        request.Headers.TryAddWithoutValidation({}, {});",
                    py_str(k),
                    py_str(v)
                ));
            }
            let content = match body_text(req) {
                Some(b) => format!(
                    "\n        request.Content = new StringContent({}, Encoding.UTF8, \"application/json\");",
                    py_str(&b)
                ),
                None => String::new(),
            };
            format!(
                "using System;\nusing System.Net.Http;\nusing System.Text;\nusing System.Threading.Tasks;\n\nclass Program {{\n    static async Task Main() {{\n        using var client = new HttpClient();\n        var request = new HttpRequestMessage(new HttpMethod({}), {});{}{}\n        var response = await client.SendAsync(request);\n        Console.WriteLine((int)response.StatusCode);\n        Console.WriteLine(await response.Content.ReadAsStringAsync());\n    }}\n}}\n",
                py_str(&req.method),
                py_str(&req.url),
                content,
                hdrs
            )
        }
        SnippetLang::Ruby => {
            let mut hdrs = String::new();
            for (k, v) in &req.headers {
                hdrs.push_str(&format!("\nrequest[{}] = {}", rb_str(k), rb_str(v)));
            }
            let body = match body_text(req) {
                Some(b) => format!("\nrequest.body = {}", rb_str(&b)),
                None => String::new(),
            };
            let klass = match req.method.as_str() {
                "POST" => "Post",
                "PUT" => "Put",
                "PATCH" => "Patch",
                "DELETE" => "Delete",
                "HEAD" => "Head",
                "OPTIONS" => "Options",
                _ => "Get",
            };
            format!(
                "# {} {}\nrequire \"net/http\"\nrequire \"uri\"\n\nuri = URI({})\nhttp = Net::HTTP.new(uri.host, uri.port)\nhttp.use_ssl = uri.scheme == \"https\"\nrequest = Net::HTTP::{}.new(uri){}{}\nresponse = http.request(request)\nputs response.code\nputs response.body\n",
                req.method,
                req.url,
                rb_str(&req.url),
                klass,
                hdrs,
                body
            )
        }
        SnippetLang::Swift => {
            let mut hdrs = String::new();
            for (k, v) in &req.headers {
                hdrs.push_str(&format!(
                    "\nrequest.setValue({}, forHTTPHeaderField: {})",
                    py_str(v),
                    py_str(k)
                ));
            }
            let body = match body_text(req) {
                Some(b) => format!("\nrequest.httpBody = {}.data(using: .utf8)", py_str(&b)),
                None => String::new(),
            };
            format!(
                "import Foundation\n\nvar request = URLRequest(url: URL(string: {})!)\nrequest.httpMethod = {}{}{}\nlet (data, response) = try await URLSession.shared.data(for: request)\nprint((response as? HTTPURLResponse)?.statusCode ?? 0)\nprint(String(data: data, encoding: .utf8) ?? \"\")\n",
                py_str(&req.url),
                py_str(&req.method),
                hdrs,
                body
            )
        }
        SnippetLang::Kotlin => {
            let body_expr = match body_text(req) {
                Some(b) => format!("HttpRequest.BodyPublishers.ofString({})", py_str(&b)),
                None => "HttpRequest.BodyPublishers.noBody()".to_string(),
            };
            let mut hdrs = String::new();
            for (k, v) in &req.headers {
                hdrs.push_str(&format!("\n        .header({}, {})", py_str(k), py_str(v)));
            }
            format!(
                "import java.net.URI\nimport java.net.http.HttpClient\nimport java.net.http.HttpRequest\nimport java.net.http.HttpResponse\n\nfun main() {{\n    val client = HttpClient.newHttpClient()\n    val request = HttpRequest.newBuilder()\n        .uri(URI.create({}))\n        .method({}, {}){}\n        .build()\n    val response = client.send(request, HttpResponse.BodyHandlers.ofString())\n    println(response.statusCode())\n    println(response.body())\n}}\n",
                py_str(&req.url),
                py_str(&req.method),
                body_expr,
                hdrs
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::PreparedBody;

    fn req() -> PreparedRequest {
        PreparedRequest {
            method: "POST".into(),
            url: "https://api.test/x?a=1".into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: PreparedBody::Bytes(br#"{"a":1}"#.to_vec()),
            digest: None,
            ntlm: None,
            body_preview: String::new(),
        }
    }

    #[test]
    fn curl_snippet_contains_method_url_and_body() {
        let s = snippet(SnippetLang::Curl, &req());
        assert!(s.starts_with("curl -X POST 'https://api.test/x?a=1'"));
        assert!(s.contains("-H 'Content-Type: application/json'"));
        assert!(s.contains("--data-raw '{\"a\":1}'"));
    }

    #[test]
    fn all_langs_produce_output() {
        for l in SnippetLang::ALL {
            let s = snippet(l, &req());
            assert!(s.contains("https://api.test/x?a=1"), "{:?}", l);
            assert!(s.contains("POST"), "{:?}", l);
        }
    }
}

#[cfg(test)]
mod more_lang_tests {
    use super::*;

    fn req() -> PreparedRequest {
        PreparedRequest {
            method: "POST".into(),
            url: "https://api.example.com/v1/items?q=1".into(),
            headers: vec![
                ("Content-Type".into(), "application/json".into()),
                ("X-Test".into(), "a\"b".into()),
            ],
            body: PreparedBody::Bytes(b"{\"name\":\"Ada\"}".to_vec()),
            digest: None,
            ntlm: None,
            body_preview: String::new(),
        }
    }

    #[test]
    fn generates_added_language_snippets() {
        let r = req();
        let java = snippet(SnippetLang::Java, &r);
        assert!(java.contains("HttpClient.newHttpClient()"), "{java}");
        assert!(
            java.contains(".uri(URI.create(\"https://api.example.com/v1/items?q=1\"))"),
            "{java}"
        );
        assert!(
            java.contains(".header(\"Content-Type\", \"application/json\")"),
            "{java}"
        );
        assert!(java.contains("BodyPublishers.ofString("), "{java}");

        let cs = snippet(SnippetLang::CSharp, &r);
        assert!(cs.contains("new HttpMethod(\"POST\")"), "{cs}");
        assert!(
            cs.contains("TryAddWithoutValidation(\"X-Test\", \"a\\\"b\")"),
            "{cs}"
        );
        assert!(cs.contains("ReadAsStringAsync()"), "{cs}");

        let rb = snippet(SnippetLang::Ruby, &r);
        assert!(rb.contains("Net::HTTP::Post.new(uri)"), "{rb}");
        assert!(
            rb.contains("request[\"Content-Type\"] = \"application/json\""),
            "{rb}"
        );
        assert!(rb.contains("request.body = "), "{rb}");
        assert!(
            rb.contains("http.use_ssl = uri.scheme == \"https\""),
            "{rb}"
        );

        let sw = snippet(SnippetLang::Swift, &r);
        assert!(sw.contains("request.httpMethod = \"POST\""), "{sw}");
        assert!(
            sw.contains("setValue(\"application/json\", forHTTPHeaderField: \"Content-Type\")"),
            "{sw}"
        );
        assert!(sw.contains("URLSession.shared.data(for: request)"), "{sw}");

        let kt = snippet(SnippetLang::Kotlin, &r);
        assert!(kt.contains("fun main()"), "{kt}");
        assert!(kt.contains("BodyPublishers.ofString("), "{kt}");
        assert!(
            kt.contains(".header(\"Content-Type\", \"application/json\")"),
            "{kt}"
        );

        assert_eq!(SnippetLang::ALL.len(), 11);
        for l in [
            SnippetLang::Java,
            SnippetLang::CSharp,
            SnippetLang::Ruby,
            SnippetLang::Swift,
            SnippetLang::Kotlin,
        ] {
            assert!(!snippet(l, &r).trim().is_empty());
            assert!(!l.label().is_empty());
        }
        let mut g = req();
        g.method = "GET".into();
        g.body = PreparedBody::None;
        assert!(snippet(SnippetLang::Java, &g).contains("noBody()"));
        assert!(snippet(SnippetLang::Kotlin, &g).contains("noBody()"));
        assert!(!snippet(SnippetLang::Ruby, &g).contains("request.body"));
        assert!(snippet(SnippetLang::Ruby, &g).contains("Net::HTTP::Get.new(uri)"));
        assert!(snippet(SnippetLang::CSharp, &g).contains("new HttpMethod(\"GET\")"));
        assert!(!snippet(SnippetLang::CSharp, &g).contains("StringContent"));
        assert!(!snippet(SnippetLang::Swift, &g).contains("httpBody"));
    }
}
