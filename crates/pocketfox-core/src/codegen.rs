use crate::{PreviewBody, RequestPreview};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CodeTarget {
    Curl,
    RustReqwest,
    JavaScriptFetch,
    PythonRequests,
    GoNetHttp,
    JavaHttpClient,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GeneratedCode {
    pub target: CodeTarget,
    pub profile: &'static str,
    pub code: String,
    pub warnings: Vec<String>,
    pub required_inputs: Vec<String>,
}

impl CodeTarget {
    pub const ALL: [Self; 6] = [
        Self::Curl,
        Self::RustReqwest,
        Self::JavaScriptFetch,
        Self::PythonRequests,
        Self::GoNetHttp,
        Self::JavaHttpClient,
    ];

    pub fn profile(self) -> &'static str {
        match self {
            Self::Curl => "cURL command profile v1",
            Self::RustReqwest => "Rust · reqwest 0.13",
            Self::JavaScriptFetch => "JavaScript · Fetch API",
            Self::PythonRequests => "Python · requests 2.x",
            Self::GoNetHttp => "Go · net/http (stdlib)",
            Self::JavaHttpClient => "Java · HttpClient (Java 11+)",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Curl => "curl",
            Self::RustReqwest => "rust-reqwest",
            Self::JavaScriptFetch => "javascript-fetch",
            Self::PythonRequests => "python-requests",
            Self::GoNetHttp => "go-net-http",
            Self::JavaHttpClient => "java-http-client",
        }
    }
}

impl std::str::FromStr for CodeTarget {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|target| target.key() == value)
            .ok_or_else(|| {
                format!(
                    "unsupported code target `{value}`; choose {}",
                    Self::ALL.map(Self::key).join(", ")
                )
            })
    }
}

/// Generates a deterministic, redacted-by-default snippet from a prepared request preview.
pub fn generate_request_code(preview: &RequestPreview, target: CodeTarget) -> GeneratedCode {
    if target == CodeTarget::Curl {
        let mut safe_preview = preview.clone();
        for header in &mut safe_preview.headers {
            if header.redacted {
                header.value = format!("<{}>", placeholder_name(&header.name));
            }
        }
        for field in &mut safe_preview.query {
            if field.redacted {
                field.value = format!("<{}>", placeholder_name(&field.name));
            }
        }
        let body_was_redacted = matches!(safe_preview.body, PreviewBody::Redacted { .. });
        if body_was_redacted {
            safe_preview.body = PreviewBody::Visible {
                text: "<REQUEST_BODY>".into(),
                exact: true,
            };
        }
        match &mut safe_preview.body {
            PreviewBody::File { path, .. } => *path = "<REQUEST_BODY_FILE>".into(),
            PreviewBody::Multipart { parts } => {
                for part in parts {
                    if part.file_path.is_some() {
                        part.file_path = Some("<REQUEST_BODY_FILE>".into());
                    }
                }
            }
            _ => {}
        }
        let mut generated = safe_preview.curl_command();
        if body_was_redacted {
            generated
                .warnings
                .push("request body is redacted; replace the generated placeholder".into());
        }
        if matches!(
            preview.body,
            PreviewBody::File { .. } | PreviewBody::Multipart { .. }
        ) {
            generated.warnings.push(
                "local file paths are placeholders; replace them before running the command".into(),
            );
        }
        return GeneratedCode {
            target,
            profile: target.profile(),
            code: generated.command,
            warnings: generated.warnings,
            required_inputs: required_inputs(preview),
        };
    }

    let (url, mut warnings) = request_url(preview);
    if preview.timeout != std::time::Duration::from_secs(30) {
        warnings.push("PocketFox request timeout is not included in this target".into());
    }
    if !preview.follow_redirects || preview.max_redirects != 10 {
        warnings.push("PocketFox redirect settings are not included in this target".into());
    }
    if preview.strip_sensitive_headers_on_cross_origin {
        warnings
            .push("cross-origin sensitive-header stripping is not included in this target".into());
    }

    let mut inputs = required_inputs(preview);
    let headers = preview
        .headers
        .iter()
        .map(|header| {
            let value = if header.redacted {
                let name = placeholder_name(&header.name);
                if !inputs.contains(&name) {
                    inputs.push(name.clone());
                }
                format!("<{name}>")
            } else {
                header.value.clone()
            };
            (header.name.clone(), value)
        })
        .collect::<Vec<_>>();
    let body = match &preview.body {
        PreviewBody::Empty => None,
        PreviewBody::Visible { text, exact: true } => Some(text.clone()),
        PreviewBody::Visible { .. } => {
            warnings
                .push("binary request body is omitted; attach it in the generated client".into());
            inputs.push("REQUEST_BODY_FILE".into());
            None
        }
        PreviewBody::Redacted { .. } => {
            warnings.push("request body is redacted; replace the generated placeholder".into());
            inputs.push("REQUEST_BODY".into());
            Some("<REQUEST_BODY>".into())
        }
        PreviewBody::File { .. } => {
            warnings
                .push("file body is not included; attach the file in the generated client".into());
            inputs.push("REQUEST_BODY_FILE".into());
            None
        }
        PreviewBody::Multipart { .. } => {
            warnings.push("multipart fields are not reproduced for this target".into());
            inputs.push("MULTIPART_FIELDS".into());
            None
        }
    };
    warnings.extend(preview.warnings.iter().cloned());
    inputs.sort();
    inputs.dedup();

    let code = match target {
        CodeTarget::Curl => unreachable!(),
        CodeTarget::RustReqwest => rust_reqwest(&preview.method, &url, &headers, body.as_deref()),
        CodeTarget::JavaScriptFetch => {
            javascript_fetch(&preview.method, &url, &headers, body.as_deref())
        }
        CodeTarget::PythonRequests => {
            python_requests(&preview.method, &url, &headers, body.as_deref())
        }
        CodeTarget::GoNetHttp => go_net_http(&preview.method, &url, &headers, body.as_deref()),
        CodeTarget::JavaHttpClient => {
            java_http_client(&preview.method, &url, &headers, body.as_deref())
        }
    };
    GeneratedCode {
        target,
        profile: target.profile(),
        code,
        warnings,
        required_inputs: inputs,
    }
}

fn required_inputs(preview: &RequestPreview) -> Vec<String> {
    let mut inputs = std::collections::BTreeSet::new();
    for field in preview.query.iter().filter(|field| field.redacted) {
        inputs.insert(placeholder_name(&field.name));
    }
    for header in preview.headers.iter().filter(|header| header.redacted) {
        inputs.insert(placeholder_name(&header.name));
    }
    match &preview.body {
        PreviewBody::Redacted { .. } => {
            inputs.insert("REQUEST_BODY".into());
        }
        PreviewBody::File { .. } | PreviewBody::Visible { exact: false, .. } => {
            inputs.insert("REQUEST_BODY_FILE".into());
        }
        PreviewBody::Multipart { .. } => {
            inputs.insert("MULTIPART_FIELDS".into());
        }
        _ => {}
    }
    inputs.into_iter().collect()
}

fn request_url(preview: &RequestPreview) -> (String, Vec<String>) {
    let Ok(mut url) = reqwest::Url::parse(&preview.url) else {
        return (
            preview.url.clone(),
            vec!["URL could not be parsed; query parameters were not appended".into()],
        );
    };
    url.set_fragment(None);
    if !preview.query.is_empty() {
        let mut pairs = url.query_pairs_mut();
        pairs.clear();
        for field in &preview.query {
            let value = if field.redacted {
                format!("<{}>", placeholder_name(&field.name))
            } else {
                field.value.clone()
            };
            pairs.append_pair(&field.name, &value);
        }
    }
    (url.to_string(), Vec::new())
}

fn placeholder_name(name: &str) -> String {
    let normalized = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_matches('_')
        .to_owned();
    if normalized.is_empty() {
        "REQUIRED_VALUE".into()
    } else {
        normalized
    }
}

fn quote(value: &str) -> String {
    serde_json::to_string(value).expect("strings are serializable")
}

fn rust_quote(value: &str) -> String {
    format!("{value:?}")
}

fn rust_reqwest(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> String {
    let mut code = format!(
        "let client = reqwest::blocking::Client::new();\nlet mut request = client.request(reqwest::Method::from_bytes({}.as_bytes())?, {});\n",
        rust_quote(method),
        rust_quote(url)
    );
    for (name, value) in headers {
        code.push_str(&format!(
            "request = request.header({}, {});\n",
            rust_quote(name),
            rust_quote(value)
        ));
    }
    if let Some(body) = body {
        code.push_str(&format!("request = request.body({});\n", rust_quote(body)));
    }
    code.push_str("let response = request.send()?;\nprintln!(\"{}\", response.status());");
    code
}

fn javascript_fetch(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> String {
    let headers = headers
        .iter()
        .map(|(name, value)| format!("[{}, {}]", quote(name), quote(value)))
        .collect::<Vec<_>>()
        .join(", ");
    let body = body.map_or(String::new(), |body| format!(",\n  body: {}", quote(body)));
    format!(
        "const response = await fetch({}, {{\n  method: {},\n  headers: [{}]{}\n}});\nconsole.log(response.status, await response.text());",
        quote(url),
        quote(method),
        headers,
        body
    )
}

fn python_requests(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> String {
    let headers = headers
        .iter()
        .map(|(name, value)| format!("    {}: {},", quote(name), quote(value)))
        .collect::<Vec<_>>()
        .join("\n");
    let body = body.map_or(String::new(), |body| format!("    data={},\n", quote(body)));
    format!(
        "import requests\n\nresponse = requests.request(\n    {},\n    {},\n    headers={{\n{}\n    }},\n{} )\nprint(response.status_code, response.text)",
        quote(method),
        quote(url),
        headers,
        body
    )
}

fn go_net_http(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> String {
    let body_expr = body.map_or("nil".into(), |body| {
        format!("strings.NewReader({})", quote(body))
    });
    let mut code = format!(
        "req, err := http.NewRequest({}, {}, {})\nif err != nil {{\n    return err\n}}\n",
        quote(method),
        quote(url),
        body_expr
    );
    for (name, value) in headers {
        code.push_str(&format!(
            "req.Header.Add({}, {})\n",
            quote(name),
            quote(value)
        ));
    }
    code.push_str("resp, err := http.DefaultClient.Do(req)\nif err != nil {\n    return err\n}\ndefer resp.Body.Close()\n");
    if body.is_some() {
        code.insert_str(0, "// Add imports: fmt, net/http, strings\n");
    } else {
        code.insert_str(0, "// Add imports: fmt, net/http\n");
    }
    code.push_str("fmt.Println(resp.StatusCode)");
    code
}

fn java_http_client(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> String {
    let mut code = format!(
        "var client = java.net.http.HttpClient.newHttpClient();\nvar builder = java.net.http.HttpRequest.newBuilder(java.net.URI.create({}));\n",
        quote(url)
    );
    for (name, value) in headers {
        code.push_str(&format!(
            "builder.header({}, {});\n",
            quote(name),
            quote(value)
        ));
    }
    if let Some(body) = body {
        code.push_str(&format!("var requestBody = {};\n", quote(body)));
        code.push_str(&format!(
            "builder.method({}, java.net.http.HttpRequest.BodyPublishers.ofString(requestBody));\n",
            quote(method)
        ));
    } else {
        code.push_str(&format!(
            "builder.method({}, java.net.http.HttpRequest.BodyPublishers.noBody());\n",
            quote(method)
        ));
    }
    code.push_str("var response = client.send(builder.build(), java.net.http.HttpResponse.BodyHandlers.ofString());\nSystem.out.println(response.statusCode());");
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HeaderOrigin, PreviewField, PreviewHeader, PreviewMultipartPart};

    fn preview() -> RequestPreview {
        RequestPreview {
            method: "POST".into(),
            url: "https://api.example.test/items".into(),
            url_redacted: false,
            query: vec![PreviewField {
                name: "filter".into(),
                value: "••••••".into(),
                redacted: true,
                transport_generated: false,
            }],
            headers: vec![
                PreviewHeader {
                    name: "X-Trace".into(),
                    value: "fox".into(),
                    redacted: false,
                    origin: HeaderOrigin::User,
                    transport_generated: false,
                },
                PreviewHeader {
                    name: "Authorization".into(),
                    value: "••••••".into(),
                    redacted: true,
                    origin: HeaderOrigin::CoreGenerated,
                    transport_generated: false,
                },
            ],
            body: PreviewBody::Visible {
                text: "{\"name\":\"fox\"}".into(),
                exact: true,
            },
            content_length: crate::PreviewContentLength::Known(14),
            warnings: Vec::new(),
            timeout: std::time::Duration::from_secs(30),
            follow_redirects: true,
            max_redirects: 10,
            strip_sensitive_headers_on_cross_origin: true,
            sensitive_headers: vec!["Authorization".into()],
        }
    }

    #[test]
    fn every_target_keeps_method_repeated_headers_and_redacts_sensitive_values() {
        let mut preview = preview();
        preview.headers.push(PreviewHeader {
            name: "X-Trace".into(),
            value: "second".into(),
            redacted: false,
            origin: HeaderOrigin::User,
            transport_generated: false,
        });
        for target in CodeTarget::ALL {
            let generated = generate_request_code(&preview, target);
            assert!(generated.code.contains("POST"), "{}", target.key());
            assert!(!generated.code.contains("••••••"), "{}", target.key());
            if target != CodeTarget::Curl {
                assert!(generated.code.contains("X-Trace"), "{}", target.key());
                assert_eq!(generated.required_inputs, ["AUTHORIZATION", "FILTER"]);
            }
        }
    }

    #[test]
    fn redacted_body_creates_a_required_placeholder_and_warning() {
        let mut preview = preview();
        preview.body = PreviewBody::Redacted { size_bytes: 21 };
        let generated = generate_request_code(&preview, CodeTarget::PythonRequests);
        assert!(generated.code.contains("REQUEST_BODY"));
        assert!(
            generated
                .warnings
                .iter()
                .any(|warning| warning.contains("redacted"))
        );
        assert!(generated.required_inputs.contains(&"REQUEST_BODY".into()));
    }

    #[test]
    fn target_names_are_stable_and_invalid_values_are_rejected() {
        assert_eq!(
            "rust-reqwest".parse::<CodeTarget>().unwrap(),
            CodeTarget::RustReqwest
        );
        assert!("rust".parse::<CodeTarget>().is_err());
    }

    #[test]
    fn curl_target_uses_the_existing_safe_command_generator() {
        let generated = generate_request_code(&preview(), CodeTarget::Curl);
        assert!(generated.code.starts_with("curl --request 'POST'"));
        assert!(generated.code.contains("<AUTHORIZATION>"));
        assert!(!generated.code.contains("••••••"));
    }

    #[test]
    fn codegen_does_not_embed_local_file_paths_and_deduplicates_required_inputs() {
        let mut preview = preview();
        preview.body = PreviewBody::File {
            path: "/Users/example/private/upload.bin".into(),
            size_bytes: 12,
            content_type: "application/octet-stream".into(),
            sha256: None,
        };
        let generated = generate_request_code(&preview, CodeTarget::Curl);
        assert!(!generated.code.contains("/Users/example/private"));
        assert!(generated.code.contains("<REQUEST_BODY_FILE>"));
        assert_eq!(
            generated.required_inputs,
            ["AUTHORIZATION", "FILTER", "REQUEST_BODY_FILE"]
        );

        preview.body = PreviewBody::Redacted { size_bytes: 12 };
        let generated = generate_request_code(&preview, CodeTarget::RustReqwest);
        assert_eq!(
            generated.required_inputs,
            ["AUTHORIZATION", "FILTER", "REQUEST_BODY"]
        );
    }

    #[test]
    fn unsupported_multipart_target_reports_required_fields() {
        let mut preview = preview();
        preview.body = PreviewBody::Multipart {
            parts: vec![PreviewMultipartPart {
                name: "file".into(),
                description: "file".into(),
                value: None,
                file_path: Some("/private/file.bin".into()),
                file_name: Some("file.bin".into()),
                content_type: None,
                file_size_bytes: None,
                sha256: None,
                has_custom_headers: false,
            }],
        };
        let generated = generate_request_code(&preview, CodeTarget::JavaScriptFetch);
        assert!(!generated.code.contains("/private/file.bin"));
        assert!(
            generated
                .warnings
                .iter()
                .any(|warning| warning.contains("multipart"))
        );
        assert!(
            generated
                .required_inputs
                .contains(&"MULTIPART_FIELDS".into())
        );
    }

    #[test]
    fn go_snippet_lists_every_import_used_with_and_without_body() {
        let with_body = generate_request_code(&preview(), CodeTarget::GoNetHttp);
        assert!(
            with_body
                .code
                .starts_with("// Add imports: fmt, net/http, strings\n")
        );

        let mut without_body = preview();
        without_body.body = PreviewBody::Empty;
        let without_body = generate_request_code(&without_body, CodeTarget::GoNetHttp);
        assert!(
            without_body
                .code
                .starts_with("// Add imports: fmt, net/http\n")
        );
    }

    #[test]
    fn rust_snippet_uses_valid_escapes_for_control_characters() {
        let mut preview = preview();
        preview.body = PreviewBody::Visible {
            text: "before\0after".into(),
            exact: true,
        };

        let generated = generate_request_code(&preview, CodeTarget::RustReqwest);

        assert!(generated.code.contains(r#"request.body("before\0after")"#));
        assert!(!generated.code.contains(r#"\u0000"#));
    }
}
