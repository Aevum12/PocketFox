use crate::{
    MultipartField, MultipartFieldValue, NameValue, SavedRequest, SavedRequestBody,
    SecretLeakFinding, parse_url_query, register_local_request_file, save_collection_request,
    scan_secret_leaks,
};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CurlImportIssue {
    pub path: String,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CurlImportPreview {
    pub name: String,
    pub method: String,
    pub url: String,
    pub header_names: Vec<String>,
    pub body_kind: String,
    pub file_count: usize,
    pub issues: Vec<CurlImportIssue>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CurlImportResult {
    pub request: SavedRequest,
    pub issues: Vec<CurlImportIssue>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum PendingMultipartValue {
    Text(String),
    File(PathBuf),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingMultipartField {
    name: String,
    value: PendingMultipartValue,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum PendingBody {
    Saved(SavedRequestBody),
    BinaryFile { path: PathBuf, content_type: String },
    Multipart(Vec<PendingMultipartField>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ParsedCurl {
    request: SavedRequest,
    body: PendingBody,
    issues: Vec<CurlImportIssue>,
    file_count: usize,
}

/// Parses a shell-style cURL command without running it or writing to the workspace.
pub fn preview_curl_import(source: &str) -> Result<CurlImportPreview, String> {
    let parsed = parse_curl_import(source)?;
    Ok(CurlImportPreview {
        name: parsed.request.name,
        method: parsed.request.method,
        url: parsed.request.url,
        header_names: parsed
            .request
            .headers
            .iter()
            .map(|header| header.name.clone())
            .collect(),
        body_kind: match parsed.body {
            PendingBody::Saved(SavedRequestBody::Empty) => "none",
            PendingBody::Saved(SavedRequestBody::Raw { .. }) => "raw",
            PendingBody::Saved(SavedRequestBody::Graphql { .. }) => "graphql",
            PendingBody::Saved(SavedRequestBody::FormUrlEncoded(_)) => "form",
            PendingBody::Saved(SavedRequestBody::Multipart(_)) | PendingBody::Multipart(_) => {
                "multipart"
            }
            PendingBody::Saved(SavedRequestBody::BinaryFile { .. })
            | PendingBody::BinaryFile { .. } => "file",
        }
        .to_owned(),
        file_count: parsed.file_count,
        issues: parsed.issues,
    })
}

/// Scans the tracked request fields produced by a cURL import before any files are copied or saved.
pub fn scan_curl_import_secret_leaks(
    source: &str,
    known_secrets: &[String],
) -> Result<Vec<SecretLeakFinding>, String> {
    let parsed = parse_curl_import(source)?;
    let request = parsed.request;
    let body = match parsed.body {
        PendingBody::Saved(SavedRequestBody::Raw { text, content_type }) => {
            serde_json::json!({"kind": "raw", "text": text, "content_type": content_type})
        }
        PendingBody::Saved(SavedRequestBody::Graphql {
            document,
            variables,
            operation_name,
        }) => {
            serde_json::json!({"kind": "graphql", "document": document, "variables": variables, "operation_name": operation_name})
        }
        PendingBody::Saved(SavedRequestBody::FormUrlEncoded(fields)) => serde_json::json!({
            "kind": "form_urlencoded",
            "fields": fields.into_iter().map(|field| serde_json::json!({"name": field.name, "value": field.value})).collect::<Vec<_>>(),
        }),
        PendingBody::Saved(SavedRequestBody::Empty) => serde_json::json!({"kind": "empty"}),
        PendingBody::Saved(SavedRequestBody::Multipart(fields)) => serde_json::json!({
            "kind": "multipart",
            "fields": fields.into_iter().filter_map(|field| match field.value {
                MultipartFieldValue::Text(value) => Some(serde_json::json!({"name": field.name, "value": value})),
                MultipartFieldValue::File { .. } => None,
            }).collect::<Vec<_>>(),
        }),
        PendingBody::Saved(SavedRequestBody::BinaryFile { .. }) => {
            serde_json::json!({"kind": "binary_file"})
        }
        PendingBody::BinaryFile { .. } => serde_json::json!({"kind": "binary_file"}),
        PendingBody::Multipart(fields) => serde_json::json!({
            "kind": "multipart",
            "fields": fields.into_iter().map(|field| match field.value {
                PendingMultipartValue::Text(value) => serde_json::json!({"name": field.name, "value": value}),
                PendingMultipartValue::File(_) => serde_json::json!({"name": field.name, "value": {"kind": "file"}}),
            }).collect::<Vec<_>>(),
        }),
    };
    let candidate = serde_json::json!({
        "request": {
            "name": request.name,
            "description": request.description,
            "tags": request.tags,
            "method": request.method,
            "url": request.url,
            "path_params": request.path_params.iter().map(|field| serde_json::json!({"name": field.name, "value": field.value})).collect::<Vec<_>>(),
            "query_params": request.query_params.iter().map(|field| serde_json::json!({"name": field.name, "value": field.value})).collect::<Vec<_>>(),
            "headers": request.headers.iter().map(|field| serde_json::json!({"name": field.name, "value": field.value})).collect::<Vec<_>>(),
            "pre_request_script": request.pre_request_script,
            "post_response_script": request.post_response_script,
        },
        "body": body,
    });
    Ok(scan_secret_leaks(&candidate, known_secrets))
}

/// Imports a cURL command as a new saved request. Local file arguments become ignored runtime references.
pub fn import_curl_command(
    workspace_root: impl AsRef<Path>,
    collection_path: impl AsRef<Path>,
    source: &str,
) -> Result<CurlImportResult, String> {
    let mut parsed = parse_curl_import(source)?;
    parsed.request.body = match parsed.body {
        PendingBody::Saved(body) => body,
        PendingBody::BinaryFile { path, content_type } => SavedRequestBody::BinaryFile {
            reference: register_local_request_file(&workspace_root, path)?,
            content_type,
        },
        PendingBody::Multipart(fields) => SavedRequestBody::Multipart(
            fields
                .into_iter()
                .map(|field| {
                    let value = match field.value {
                        PendingMultipartValue::Text(text) => MultipartFieldValue::Text(text),
                        PendingMultipartValue::File(path) => MultipartFieldValue::File {
                            reference: register_local_request_file(&workspace_root, path)?,
                            content_type: None,
                        },
                    };
                    Ok(MultipartField {
                        name: field.name,
                        enabled: true,
                        value,
                        headers: Vec::new(),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?,
        ),
    };
    save_collection_request(&collection_path, &parsed.request, None)?;
    Ok(CurlImportResult {
        request: parsed.request,
        issues: parsed.issues,
    })
}

fn parse_curl_import(source: &str) -> Result<ParsedCurl, String> {
    let tokens = shell_tokens(source)?;
    let tokens = tokens.strip_prefix(&["$".to_owned()]).unwrap_or(&tokens);
    if tokens.is_empty() || !matches!(tokens[0].as_str(), "curl" | "curl.exe") {
        return Err("command must start with `curl`".into());
    }

    let mut issues = Vec::new();
    let mut method = None;
    let mut url = None;
    let mut headers = Vec::new();
    let mut body_parts = Vec::new();
    let mut multipart = Vec::new();
    let mut binary_body_file = None;
    let body_content_type = "application/x-www-form-urlencoded".to_owned();
    let mut body_was_set = false;
    let mut get_mode = false;
    let mut follow_redirects = None;
    let mut max_redirects = None;
    let mut timeout_ms = None;
    let mut verify_tls_certificates = None;
    let mut file_count = 0;
    let mut explicit_url_seen = false;
    let mut positional_urls = Vec::new();
    let mut index = 1;

    while index < tokens.len() {
        let token = &tokens[index];
        if token == "--" {
            positional_urls.extend(tokens[index + 1..].iter().cloned());
            break;
        }
        let (option, inline_value) = split_option(token);
        let option = option.as_str();
        let mut take_value = |label: &str| -> Result<String, String> {
            if let Some(value) = inline_value.as_ref() {
                if value.is_empty() {
                    return Err(format!("{label} requires a value"));
                }
                return Ok(value.clone());
            }
            index += 1;
            tokens
                .get(index)
                .filter(|value| !value.starts_with('-'))
                .cloned()
                .ok_or_else(|| format!("{label} requires a value"))
        };
        match option {
            "--url" | "-url" => {
                let value = take_value(option)?;
                if explicit_url_seen {
                    return Err("multiple --url options are not supported".into());
                }
                explicit_url_seen = true;
                url = Some(value);
            }
            "--request" | "-X" => method = Some(take_value(option)?),
            "-H" | "--header" => {
                let value = take_value(option)?;
                let header_path = format!("header[{}]", headers.len());
                if let Some((name, value)) = value.split_once(':') {
                    let name = name.trim();
                    if name.is_empty() {
                        issues.push(CurlImportIssue {
                            path: header_path,
                            message: "header without a name was skipped".into(),
                        });
                    } else if sensitive_name(name) {
                        issues.push(CurlImportIssue {
                            path: header_path,
                            message: format!("sensitive header `{name}` was excluded"),
                        });
                    } else {
                        headers.push(NameValue::new(name, value.trim_start()));
                    }
                } else {
                    issues.push(CurlImportIssue {
                        path: header_path,
                        message: "header must use `name: value` syntax and was skipped".into(),
                    });
                }
            }
            "--data" | "--data-raw" | "--data-ascii" | "-d" => {
                let value = take_value(option)?;
                body_was_set = true;
                if option != "--data-raw" && value.starts_with('@') {
                    let file = value.trim_start_matches('@');
                    if file == "-" {
                        return Err(
                            "reading cURL data from stdin is not supported by import".into()
                        );
                    }
                    let content = std::fs::read_to_string(file).map_err(|error| {
                        format!("could not read cURL data file `{file}`: {error}")
                    })?;
                    body_parts.push(content.replace(['\r', '\n', '\0'], ""));
                } else {
                    body_parts.push(value);
                }
            }
            "--data-binary" => {
                let value = take_value(option)?;
                body_was_set = true;
                if let Some(path) = value.strip_prefix('@') {
                    if path == "-" {
                        return Err(
                            "reading cURL binary data from stdin is not supported by import".into(),
                        );
                    }
                    if binary_body_file.is_some() {
                        return Err("multiple cURL binary body files are not supported".into());
                    }
                    binary_body_file = Some(PathBuf::from(path));
                    file_count += 1;
                } else {
                    body_parts.push(value);
                }
            }
            "--data-urlencode" => {
                let value = take_value(option)?;
                body_was_set = true;
                if value.starts_with('@') || value.contains('@') {
                    issues.push(CurlImportIssue {
                        path: option.to_owned(),
                        message:
                            "file-based `--data-urlencode` syntax is not supported and was skipped"
                                .into(),
                    });
                } else {
                    body_parts.push(percent_encode_data(&value));
                }
            }
            "-F" | "--form" | "--form-string" => {
                let value = take_value(option)?;
                body_was_set = true;
                let form_string = option == "--form-string";
                match parse_form_field(&value, form_string) {
                    Ok((field, file)) => {
                        if file {
                            file_count += 1;
                        }
                        multipart.push(field);
                    }
                    Err(issue) => issues.push(CurlImportIssue {
                        path: format!("form[{}]", multipart.len()),
                        message: issue,
                    }),
                }
            }
            "-G" | "--get" => get_mode = true,
            "-I" | "--head" => method = Some("HEAD".into()),
            "-L" | "--location" => follow_redirects = Some(true),
            "-k" | "--insecure" => verify_tls_certificates = Some(false),
            "--max-redirs" => {
                let value = take_value(option)?;
                max_redirects = Some(
                    value
                        .parse()
                        .map_err(|_| "--max-redirs must be a non-negative integer")?,
                );
            }
            "--max-time" => {
                let value = take_value(option)?;
                let seconds: f64 = value
                    .parse()
                    .map_err(|_| "--max-time must be a positive number of seconds")?;
                if !seconds.is_finite() || seconds <= 0.0 {
                    return Err("--max-time must be a positive number of seconds".into());
                }
                timeout_ms = Some((seconds * 1000.0).ceil() as u64);
            }
            "--cookie" | "-b" | "--user" | "-u" => {
                let kind = if matches!(option, "--cookie" | "-b") {
                    "cookie credentials"
                } else {
                    "basic credentials"
                };
                let _ = take_value(option)?;
                issues.push(CurlImportIssue {
                    path: option.to_owned(),
                    message: format!(
                        "{kind} were excluded; configure them through local secret references"
                    ),
                });
            }
            "--proxy" | "-x" | "--noproxy" | "--cacert" | "--cert" | "--key"
            | "--connect-timeout" | "--resolve" | "--connect-to" => {
                let _ = take_value(option)?;
                issues.push(CurlImportIssue {
                    path: option.to_owned(),
                    message: format!(
                        "option `{option}` is not represented in the saved request model"
                    ),
                });
            }
            "--compressed" | "--silent" | "-s" | "--show-error" | "-S" | "--fail"
            | "--fail-with-body" | "--globoff" | "--path-as-is" | "--http1.1" | "--http2"
            | "--http3" => {}
            "--next" => {
                return Err("multiple cURL transfers with `--next` are not supported".into());
            }
            value if value.starts_with('-') => issues.push(CurlImportIssue {
                path: value.to_owned(),
                message: format!("option `{value}` is not recognized and was ignored"),
            }),
            _ => positional_urls.push(token.clone()),
        }
        index += 1;
    }

    let raw_url = url
        .or_else(|| positional_urls.first().cloned())
        .ok_or("cURL command is missing a URL")?;
    if !explicit_url_seen && positional_urls.len() > 1 {
        return Err("multiple positional values found; use `--url` to disambiguate unsupported shell options".into());
    }
    let (mut clean_url, mut query) = parse_url_query(&raw_url)?;
    if get_mode && !multipart.is_empty() {
        return Err("`--get` cannot be combined with cURL binary or multipart body options".into());
    }
    if get_mode && (binary_body_file.is_some() || !body_parts.is_empty()) {
        if let Some(path) = binary_body_file.take() {
            let data = std::fs::read_to_string(&path).map_err(|error| {
                format!(
                    "could not read cURL GET data file `{}`: {error}",
                    path.display()
                )
            })?;
            body_parts.push(data);
        }
        let joined = body_parts.join("&");
        let (_, fields) = parse_url_query(&format!("https://curl.invalid/?{joined}"))?;
        query.extend(fields);
        body_parts.clear();
        body_was_set = false;
    }
    query.retain(|field| {
        if sensitive_name(&field.name) {
            issues.push(CurlImportIssue {
                path: "url.query".into(),
                message: format!("sensitive query parameter `{}` was excluded", field.name),
            });
            false
        } else {
            true
        }
    });
    if let Some((sanitized, credential_present)) = strip_url_userinfo(&clean_url) {
        clean_url = sanitized;
        if credential_present {
            issues.push(CurlImportIssue {
                path: "url.userinfo".into(),
                message: "URL credentials were excluded".into(),
            });
        }
    }
    let method = method
        .unwrap_or_else(|| {
            if body_was_set {
                "POST".into()
            } else {
                "GET".into()
            }
        })
        .to_ascii_uppercase();
    let name = request_name(&method, &clean_url);
    let has_multipart = !multipart.is_empty();
    let has_binary_file = binary_body_file.is_some();
    if (has_binary_file && (!body_parts.is_empty() || has_multipart))
        || (has_multipart && !body_parts.is_empty())
    {
        return Err(
            "mixing cURL raw, binary-file and multipart body modes is not supported".into(),
        );
    }
    let body = if let Some(path) = binary_body_file {
        if !path.is_file() {
            return Err(format!("cURL body file does not exist: {}", path.display()));
        }
        PendingBody::BinaryFile {
            path,
            content_type: body_content_type,
        }
    } else if !multipart.is_empty() {
        PendingBody::Multipart(multipart)
    } else if body_was_set {
        let text = body_parts.join("&");
        let content_type = headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case("content-type"))
            .map(|header| header.value.clone())
            .unwrap_or_else(|| body_content_type.clone());
        PendingBody::Saved(SavedRequestBody::Raw { text, content_type })
    } else {
        PendingBody::Saved(SavedRequestBody::Empty)
    };
    if body_was_set || has_multipart || has_binary_file {
        issues.push(CurlImportIssue {
            path: "body".into(),
            message: "request body is copied as provided; review it for secrets before importing"
                .into(),
        });
    }
    let request = SavedRequest {
        id: format!("curl-{}", uuid::Uuid::new_v4().simple()),
        name,
        description: String::new(),
        tags: Vec::new(),
        method,
        url: clean_url,
        path_params: Vec::new(),
        query_params: query,
        headers,
        authorization: crate::AuthorizationDraft::None,
        body: SavedRequestBody::Empty,
        pre_request_script: String::new(),
        post_response_script: String::new(),
        timeout_ms,
        follow_redirects,
        max_redirects,
        verify_tls_certificates,
        strip_sensitive_headers_on_cross_origin: None,
        additional_sensitive_headers: Vec::new(),
        record_history: true,
        snapshot: String::new(),
    };
    Ok(ParsedCurl {
        request,
        body,
        issues,
        file_count,
    })
}

fn shell_tokens(source: &str) -> Result<Vec<String>, String> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Quote {
        None,
        Single,
        Double,
    }
    let mut quote = Quote::None;
    let mut escaped = false;
    let mut token = String::new();
    let mut tokens = Vec::new();
    let mut token_started = false;
    let mut chars = source.chars().peekable();
    while let Some(character) = chars.next() {
        if escaped {
            if character != '\n' && character != '\r' {
                token.push(character);
                token_started = true;
            }
            escaped = false;
            continue;
        }
        match (quote, character) {
            (Quote::None, '\\') | (Quote::Double, '\\') => escaped = true,
            (Quote::None, '\'') => {
                quote = Quote::Single;
                token_started = true;
            }
            (Quote::Single, '\'') => quote = Quote::None,
            (Quote::None, '"') => {
                quote = Quote::Double;
                token_started = true;
            }
            (Quote::Double, '"') => quote = Quote::None,
            (Quote::None, '#') if !token_started => {
                while chars.next().is_some_and(|next| next != '\n') {}
            }
            (Quote::None, character) if character.is_whitespace() => {
                if token_started {
                    tokens.push(std::mem::take(&mut token));
                    token_started = false;
                }
            }
            (_, character) => {
                token.push(character);
                token_started = true;
            }
        }
    }
    if escaped {
        return Err("cURL command ends with an incomplete escape".into());
    }
    if quote != Quote::None {
        return Err("cURL command has an unclosed quote".into());
    }
    if token_started {
        tokens.push(token);
    }
    Ok(tokens)
}

fn split_option(token: &str) -> (String, Option<String>) {
    if token.starts_with("--")
        && let Some((option, value)) = token.split_once('=')
    {
        return (option.to_owned(), Some(value.to_owned()));
    }
    for option in ["-X", "-H", "-d", "-F", "-b", "-u", "-x"] {
        if token.starts_with(option) && token.len() > option.len() {
            return (option.to_owned(), Some(token[option.len()..].to_owned()));
        }
    }
    (token.to_owned(), None)
}

fn parse_form_field(
    value: &str,
    form_string: bool,
) -> Result<(PendingMultipartField, bool), String> {
    let (name, raw_value) = value
        .split_once('=')
        .ok_or("multipart field must use `name=value` syntax")?;
    if name.is_empty() {
        return Err("multipart field name must not be empty".into());
    }
    if !form_string && raw_value.starts_with('@') {
        let path = raw_value
            .trim_start_matches('@')
            .split(';')
            .next()
            .unwrap_or_default();
        if path.is_empty() {
            return Err("multipart file field is missing a path".into());
        }
        let path = PathBuf::from(path);
        if !path.is_file() {
            return Err(format!("multipart file does not exist: {}", path.display()));
        }
        return Ok((
            PendingMultipartField {
                name: name.into(),
                value: PendingMultipartValue::File(path),
            },
            true,
        ));
    }
    if !form_string && raw_value.starts_with('<') {
        return Err(
            "`<file` multipart values are not supported; use a file field or paste the text".into(),
        );
    }
    Ok((
        PendingMultipartField {
            name: name.into(),
            value: PendingMultipartValue::Text(raw_value.into()),
        },
        false,
    ))
}

fn percent_encode_data(value: &str) -> String {
    let encode = |value: &str| {
        value
            .bytes()
            .map(|byte| {
                if byte.is_ascii_alphanumeric() || b"*-._".contains(&byte) {
                    (byte as char).to_string()
                } else if byte == b' ' {
                    "+".to_owned()
                } else {
                    format!("%{byte:02X}")
                }
            })
            .collect::<String>()
    };
    if let Some((name, value)) = value.split_once('=') {
        format!("{name}={}", encode(value))
    } else {
        encode(value)
    }
}

fn strip_url_userinfo(url: &str) -> Option<(String, bool)> {
    let scheme_end = url.find("://")? + 3;
    let authority_end = url[scheme_end..]
        .find(['/', '?', '#'])
        .map(|index| scheme_end + index)
        .unwrap_or(url.len());
    let authority = &url[scheme_end..authority_end];
    let at = authority.rfind('@')?;
    Some((
        format!(
            "{}{}{}",
            &url[..scheme_end],
            &authority[at + 1..],
            &url[authority_end..]
        ),
        true,
    ))
}

fn request_name(method: &str, url: &str) -> String {
    let authority_and_path = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url)
        .split(['?', '#'])
        .next()
        .unwrap_or(url);
    format!("{method} {authority_and_path}")
}

fn sensitive_name(name: &str) -> bool {
    let normalized = name.to_ascii_lowercase().replace(['_', '-'], "");
    [
        "authorization",
        "cookie",
        "token",
        "apikey",
        "secret",
        "password",
        "credential",
    ]
    .iter()
    .any(|marker| normalized.contains(marker))
}

#[cfg(test)]
mod tests {
    use super::{
        import_curl_command, percent_encode_data, preview_curl_import,
        scan_curl_import_secret_leaks,
    };
    use crate::{
        SavedRequestBody, create_collection, load_collection_request, open_or_create_workspace,
    };
    use std::{fs, time::SystemTime};

    #[test]
    fn previews_shell_curl_request_and_reports_excluded_credentials() {
        let preview = preview_curl_import(
            "curl --request POST --url 'https://user:pass@example.test/items?token=abc&active=1' \\\n+             -H 'Authorization: Bearer abc' -H 'X-Test: yes' \\\n+             --data-raw '{\"name\":\"Ada\"}' --insecure --max-time 2",
        )
        .unwrap();
        assert_eq!(preview.method, "POST");
        assert_eq!(preview.url, "https://example.test/items");
        assert_eq!(preview.header_names, vec!["X-Test"]);
        assert_eq!(preview.body_kind, "raw");
        assert!(preview.issues.iter().any(|issue| issue.path == "url.query"));
        assert!(
            preview
                .issues
                .iter()
                .any(|issue| issue.path == "url.userinfo")
        );
        assert!(
            preview
                .issues
                .iter()
                .any(|issue| issue.message.contains("sensitive header"))
        );
    }

    #[test]
    fn c_url_import_secret_scan_checks_text_body_and_never_returns_values() {
        let secret = "mongodb://admin:long-password@db.example.test/app";
        let findings = scan_curl_import_secret_leaks(
            &format!("curl --data-raw '{secret}' https://example.test"),
            &[],
        )
        .unwrap();
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule_id, "database-connection-password");
        assert!(findings[0].path.contains("body"));
        assert!(!format!("{:?}", findings).contains("long-password"));
    }

    #[test]
    fn imports_curl_request_and_keeps_local_uploads_in_ignored_runtime() {
        let suffix = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pocketfox-curl-import-{}-{suffix}",
            std::process::id()
        ));
        open_or_create_workspace(&root).unwrap();
        let collection = create_collection(&root, "Imported").unwrap();
        let upload = root.join("upload.txt");
        fs::write(&upload, "file contents").unwrap();
        let command = format!(
            "curl -F 'name=Ada' -F 'upload=@{}' https://example.test/users",
            upload.display()
        );
        let result = import_curl_command(&root, &collection.path, &command).unwrap();
        assert_eq!(result.request.method, "POST");
        let loaded = load_collection_request(&collection.path, &result.request.id).unwrap();
        assert_eq!(loaded.name, "POST example.test/users");
        assert!(
            !collection
                .path
                .join(format!("requests/{}.json", loaded.id))
                .display()
                .to_string()
                .contains("upload.txt")
        );
        let references =
            fs::read_to_string(root.join("runtime/request-file-references.json")).unwrap();
        assert!(references.contains(&upload.display().to_string()));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_malformed_shell_and_multi_transfer_commands() {
        assert!(preview_curl_import("curl --url 'https://example.test").is_err());
        assert!(preview_curl_import("curl https://a.test --next https://b.test").is_err());
        assert!(preview_curl_import("wget https://a.test").is_err());
    }

    #[test]
    fn get_mode_moves_data_into_query_and_excludes_sensitive_values() {
        let preview = preview_curl_import(
            "curl -G --data 'access_token=hidden&active=1' https://api.example.test/items",
        )
        .unwrap();
        assert_eq!(preview.body_kind, "none");
        assert!(
            preview
                .issues
                .iter()
                .any(|issue| issue.message.contains("access_token"))
        );
        assert!(!format!("{preview:?}").contains("hidden"));
    }

    #[test]
    fn data_urlencode_encodes_content_but_preserves_already_encoded_name() {
        assert_eq!(percent_encode_data("search=a b"), "search=a+b");
        assert_eq!(percent_encode_data("free text"), "free+text");
    }

    #[test]
    fn data_file_import_reads_text_and_strips_crlf_and_nul() {
        let suffix = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let file = std::env::temp_dir().join(format!(
            "pocketfox-curl-data-{}-{suffix}",
            std::process::id()
        ));
        fs::write(&file, b"first\r\n\0second").unwrap();
        let root = std::env::temp_dir().join(format!(
            "pocketfox-curl-data-workspace-{}-{suffix}",
            std::process::id()
        ));
        open_or_create_workspace(&root).unwrap();
        let collection = create_collection(&root, "Imported").unwrap();
        let imported = import_curl_command(
            &root,
            &collection.path,
            &format!(
                "curl --data @{} https://api.example.test/submit",
                file.display()
            ),
        )
        .unwrap();
        assert!(matches!(
            imported.request.body,
            SavedRequestBody::Raw { ref text, .. } if text == "firstsecond"
        ));
        fs::remove_file(file).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}
