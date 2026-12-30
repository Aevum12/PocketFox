use pocketfox_core::{
    AuthorizationDraft, HttpRequest, HttpRequestDraft, NameValue, RequestBodyDraft,
    VariableDefinition, VariableScopes,
};
use std::{path::PathBuf, time::Duration};

#[derive(Debug)]
pub(crate) struct ParsedRequestArgs {
    pub(crate) draft: HttpRequestDraft,
    pub(crate) timeout: Option<Duration>,
    pub(crate) transport: TransportOverrides,
    pub(crate) output_path: Option<PathBuf>,
    pub(crate) show_request_headers: bool,
    pub(crate) body_file_path: Option<PathBuf>,
    pub(crate) variable_scopes: VariableScopes,
}

#[derive(Debug, Default)]
pub(crate) struct TransportOverrides {
    follow_redirects: Option<bool>,
    max_redirects: Option<usize>,
    verify_tls_certificates: Option<bool>,
    strip_sensitive_headers: Option<bool>,
    sensitive_headers: Vec<String>,
}

impl TransportOverrides {
    pub(crate) fn tls_verification_override(&self) -> Option<bool> {
        self.verify_tls_certificates
    }

    pub(crate) fn apply(self, request: &mut HttpRequest) {
        if let Some(follow) = self.follow_redirects {
            request.follow_redirects = follow;
        }
        if let Some(maximum) = self.max_redirects {
            request.max_redirects = maximum;
        }
        if let Some(verify) = self.verify_tls_certificates {
            request.verify_tls_certificates = verify;
        }
        if let Some(strip) = self.strip_sensitive_headers {
            request.strip_sensitive_headers_on_cross_origin = strip;
        }
        request.sensitive_headers.extend(self.sensitive_headers);
    }
}

pub(crate) fn parse_transport_option(
    option: &str,
    args: &mut impl Iterator<Item = String>,
    redirects: &mut TransportOverrides,
) -> Result<bool, String> {
    match option {
        "--no-follow-redirects" => {
            if redirects.follow_redirects.is_some() {
                return Err("redirect following can only be configured once".into());
            }
            redirects.follow_redirects = Some(false);
        }
        "--insecure" => {
            if redirects.verify_tls_certificates.is_some() {
                return Err("TLS certificate verification can only be configured once".into());
            }
            redirects.verify_tls_certificates = Some(false);
        }
        "--max-redirects" => {
            if redirects.max_redirects.is_some() {
                return Err("--max-redirects can only be specified once".into());
            }
            let value = args.next().ok_or("--max-redirects requires a count")?;
            redirects.max_redirects = Some(
                value
                    .parse::<usize>()
                    .map_err(|_| "--max-redirects must be a non-negative integer".to_owned())?,
            );
        }
        "--allow-sensitive-redirect-headers" => {
            if redirects.strip_sensitive_headers.is_some() {
                return Err("sensitive redirect headers can only be configured once".into());
            }
            redirects.strip_sensitive_headers = Some(false);
        }
        "--sensitive-header" => {
            let name = args.next().ok_or("--sensitive-header requires a name")?;
            if name.trim().is_empty() {
                return Err("--sensitive-header name cannot be empty".into());
            }
            redirects.sensitive_headers.push(name.trim().to_owned());
        }
        _ => return Ok(false),
    }
    Ok(true)
}

pub(crate) fn parse_request_args(
    method: String,
    url: String,
    mut args: impl Iterator<Item = String>,
) -> Result<ParsedRequestArgs, String> {
    let mut query_params = Vec::new();
    let mut path_params = Vec::new();
    let mut headers = Vec::new();
    let mut body = RequestBodyDraft::None;
    let mut body_set = false;
    let mut timeout = None;
    let mut redirects = TransportOverrides::default();
    let mut output_path = None;
    let mut show_request_headers = false;
    let mut body_file_path = None;
    let mut variable_scopes = VariableScopes::default();

    while let Some(option) = args.next() {
        if parse_transport_option(&option, &mut args, &mut redirects)? {
            continue;
        }
        match option.as_str() {
            "--show-request-headers" => {
                if show_request_headers {
                    return Err("--show-request-headers can only be specified once".into());
                }
                show_request_headers = true;
            }
            "--query" => query_params.push(parse_pair(
                &args.next().ok_or("--query requires name=value")?,
                '=',
                "query",
            )?),
            "--path-var" => {
                let parameter = parse_pair(
                    &args.next().ok_or("--path-var requires name=value")?,
                    '=',
                    "path variable",
                )?;
                if path_params
                    .iter()
                    .any(|existing: &NameValue| existing.name == parameter.name)
                {
                    return Err(format!(
                        "path variable `{}` can only be specified once",
                        parameter.name
                    ));
                }
                path_params.push(parameter);
            }
            "--header" => headers.push(parse_pair(
                &args.next().ok_or("--header requires name:value")?,
                ':',
                "header",
            )?),
            "--body" | "--json" | "--body-file" => {
                if body_set {
                    return Err("use only one of --body, --json, and --body-file".to_owned());
                }
                let value = args
                    .next()
                    .ok_or_else(|| format!("{option} requires a value"))?;
                body = if option == "--json" {
                    RequestBodyDraft::Json(value)
                } else if option == "--body-file" {
                    body_file_path = Some(PathBuf::from(value));
                    RequestBodyDraft::Raw {
                        bytes: Vec::new(),
                        content_type: None,
                    }
                } else {
                    RequestBodyDraft::RawText {
                        text: value,
                        content_type: None,
                    }
                };
                body_set = true;
            }
            "--content-type" => {
                let content_type = args.next().ok_or("--content-type requires a value")?;
                match &mut body {
                    RequestBodyDraft::Raw {
                        content_type: current,
                        ..
                    }
                    | RequestBodyDraft::RawText {
                        content_type: current,
                        ..
                    } if current.is_none() => *current = Some(content_type),
                    RequestBodyDraft::None if !body_set => {
                        return Err("--content-type requires --body before it".to_owned());
                    }
                    _ => return Err("--content-type can only be used with --body".to_owned()),
                }
            }
            "--timeout-ms" => {
                if timeout.is_some() {
                    return Err("--timeout-ms can only be specified once".to_owned());
                }
                let value = args.next().ok_or("--timeout-ms requires milliseconds")?;
                let milliseconds = value
                    .parse::<u64>()
                    .map_err(|_| "--timeout-ms must be a positive integer")?;
                if milliseconds == 0 {
                    return Err("--timeout-ms must be greater than zero".to_owned());
                }
                timeout = Some(Duration::from_millis(milliseconds));
            }
            "--output" => {
                if output_path.is_some() {
                    return Err("--output can only be specified once".to_owned());
                }
                output_path = Some(PathBuf::from(
                    args.next().ok_or("--output requires a file path")?,
                ));
            }
            "--env-var" | "--global-var" => {
                let assignment = args
                    .next()
                    .ok_or_else(|| format!("{option} requires name=value"))?;
                let (name, value) = assignment
                    .split_once('=')
                    .ok_or_else(|| format!("{option} requires name=value"))?;
                let name = name.trim();
                if name.is_empty() {
                    return Err(format!("{option} variable name cannot be empty"));
                }
                let definition = VariableDefinition::from_source(value, format!("CLI {option}"));
                match option.as_str() {
                    "--env-var" => variable_scopes
                        .environment
                        .insert(name.to_owned(), definition),
                    _ => variable_scopes
                        .workspace
                        .insert(name.to_owned(), definition),
                };
            }
            _ => return Err(format!("unknown request option `{option}`")),
        }
    }

    Ok(ParsedRequestArgs {
        draft: HttpRequestDraft {
            method,
            url,
            path_params,
            query_params,
            headers,
            authorization: AuthorizationDraft::None,
            body,
        },
        timeout,
        transport: redirects,
        output_path,
        show_request_headers,
        body_file_path,
        variable_scopes,
    })
}

fn parse_pair(input: &str, separator: char, label: &str) -> Result<NameValue, String> {
    let (name, value) = input
        .split_once(separator)
        .ok_or_else(|| format!("{label} must contain `{separator}`"))?;
    if name.trim().is_empty() {
        return Err(format!("{label} name cannot be empty"));
    }
    Ok(NameValue::new(name.trim(), value))
}

#[cfg(test)]
mod tests {
    use super::parse_request_args;
    use pocketfox_core::{HttpMethod, HttpRequest, RequestBodyDraft};

    #[test]
    fn parses_repeated_query_headers_and_raw_body() {
        let draft = parse_request_args(
            "POST".into(),
            "https://example.test".into(),
            [
                "--query".into(),
                "tag=a=b".into(),
                "--query".into(),
                "tag=two".into(),
                "--header".into(),
                "X-Trace: a:b".into(),
                "--body".into(),
                "payload".into(),
                "--content-type".into(),
                "text/plain".into(),
            ]
            .into_iter(),
        )
        .unwrap();
        assert_eq!(draft.draft.query_params.len(), 2);
        assert_eq!(draft.draft.query_params[0].value, "a=b");
        assert_eq!(draft.draft.headers[0].value, " a:b");
        assert_eq!(
            draft.draft.body,
            RequestBodyDraft::RawText {
                text: "payload".into(),
                content_type: Some("text/plain".into())
            }
        );
    }

    #[test]
    fn parses_path_variable_overrides_and_rejects_duplicates() {
        let parsed = parse_request_args(
            "GET".into(),
            "https://example.test/users/:id".into(),
            ["--path-var".into(), "id=42".into()].into_iter(),
        )
        .unwrap();
        assert_eq!(parsed.draft.path_params[0].name, "id");
        assert_eq!(parsed.draft.path_params[0].value, "42");
        assert!(
            parse_request_args(
                "GET".into(),
                "https://example.test/users/:id".into(),
                [
                    "--path-var".into(),
                    "id=42".into(),
                    "--path-var".into(),
                    "id=43".into(),
                ]
                .into_iter(),
            )
            .is_err()
        );
    }

    #[test]
    fn json_body_selects_json_mode() {
        let draft = parse_request_args(
            "POST".into(),
            "https://example.test".into(),
            ["--json".into(), r#"{"ok":true}"#.into()].into_iter(),
        )
        .unwrap();
        assert_eq!(
            draft.draft.body,
            RequestBodyDraft::Json(r#"{"ok":true}"#.into())
        );
    }

    #[test]
    fn parses_timeout_in_milliseconds() {
        let parsed = parse_request_args(
            "GET".into(),
            "https://example.test".into(),
            ["--timeout-ms".into(), "2500".into()].into_iter(),
        )
        .unwrap();
        assert_eq!(parsed.timeout, Some(std::time::Duration::from_millis(2500)));
    }

    #[test]
    fn parses_redirect_overrides_for_the_shared_request() {
        let parsed = parse_request_args(
            "GET".into(),
            "https://example.test".into(),
            [
                "--no-follow-redirects".into(),
                "--max-redirects".into(),
                "3".into(),
                "--insecure".into(),
                "--sensitive-header".into(),
                "X-Api-Key".into(),
                "--allow-sensitive-redirect-headers".into(),
            ]
            .into_iter(),
        )
        .unwrap();
        let mut request = HttpRequest::new(HttpMethod::Get, "https://example.test");
        parsed.transport.apply(&mut request);

        assert!(!request.follow_redirects);
        assert_eq!(request.max_redirects, 3);
        assert!(!request.verify_tls_certificates);
        assert!(!request.strip_sensitive_headers_on_cross_origin);
        assert!(
            request
                .sensitive_headers
                .iter()
                .any(|name| name == "X-Api-Key")
        );
    }

    #[test]
    fn rejects_duplicate_or_invalid_redirect_options() {
        assert!(
            parse_request_args(
                "GET".into(),
                "https://example.test".into(),
                ["--max-redirects".into(), "x".into()].into_iter(),
            )
            .is_err()
        );
        assert!(
            parse_request_args(
                "GET".into(),
                "https://example.test".into(),
                [
                    "--max-redirects".into(),
                    "1".into(),
                    "--max-redirects".into(),
                    "2".into()
                ]
                .into_iter(),
            )
            .is_err()
        );
        assert!(
            parse_request_args(
                "GET".into(),
                "https://example.test".into(),
                ["--sensitive-header".into(), " ".into()].into_iter(),
            )
            .is_err()
        );
    }

    #[test]
    fn parses_variable_overrides_into_shared_scopes() {
        let parsed = parse_request_args(
            "GET".into(),
            "https://{{host}}/items/{{id}}".into(),
            [
                "--env-var".into(),
                "host=api.example.test".into(),
                "--env-var".into(),
                "id=42".into(),
                "--global-var".into(),
                "token=a=b".into(),
            ]
            .into_iter(),
        )
        .unwrap();

        assert_eq!(
            parsed.variable_scopes.environment["host"].value,
            "api.example.test"
        );
        assert_eq!(parsed.variable_scopes.environment["id"].value, "42");
        assert_eq!(parsed.variable_scopes.workspace["token"].value, "a=b");
    }

    #[test]
    fn rejects_invalid_variable_overrides() {
        assert!(
            parse_request_args(
                "GET".into(),
                "https://example.test".into(),
                ["--env-var".into(), "=empty".into()].into_iter(),
            )
            .is_err()
        );
        assert!(
            parse_request_args(
                "GET".into(),
                "https://example.test".into(),
                ["--global-var".into(), "missing-equals".into()].into_iter(),
            )
            .is_err()
        );
    }

    #[test]
    fn parses_output_path_and_rejects_repeated_output() {
        let parsed = parse_request_args(
            "GET".into(),
            "https://example.test".into(),
            ["--output".into(), "response.bin".into()].into_iter(),
        )
        .unwrap();
        assert_eq!(parsed.output_path, Some("response.bin".into()));
        assert!(
            parse_request_args(
                "GET".into(),
                "https://example.test".into(),
                [
                    "--output".into(),
                    "one.bin".into(),
                    "--output".into(),
                    "two.bin".into(),
                ]
                .into_iter(),
            )
            .is_err()
        );
    }

    #[test]
    fn parses_request_header_diagnostics_flag_once() {
        let parsed = parse_request_args(
            "GET".into(),
            "https://example.test".into(),
            ["--show-request-headers".into()].into_iter(),
        )
        .unwrap();
        assert!(parsed.show_request_headers);
        assert!(
            parse_request_args(
                "GET".into(),
                "https://example.test".into(),
                [
                    "--show-request-headers".into(),
                    "--show-request-headers".into()
                ]
                .into_iter(),
            )
            .is_err()
        );
    }

    #[test]
    fn parses_body_file_and_rejects_conflicting_body_modes() {
        let parsed = parse_request_args(
            "POST".into(),
            "https://example.test".into(),
            [
                "--body-file".into(),
                "payload.bin".into(),
                "--content-type".into(),
                "application/octet-stream".into(),
            ]
            .into_iter(),
        )
        .unwrap();
        assert_eq!(parsed.body_file_path, Some("payload.bin".into()));
        assert_eq!(
            parsed.draft.body,
            RequestBodyDraft::Raw {
                bytes: Vec::new(),
                content_type: Some("application/octet-stream".into())
            }
        );
        assert!(
            parse_request_args(
                "POST".into(),
                "https://example.test".into(),
                [
                    "--body-file".into(),
                    "payload.bin".into(),
                    "--json".into(),
                    "{}".into()
                ]
                .into_iter()
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_invalid_or_duplicate_timeout_options() {
        assert!(
            parse_request_args(
                "GET".into(),
                "https://example.test".into(),
                ["--timeout-ms".into(), "soon".into()].into_iter(),
            )
            .is_err()
        );
        assert!(
            parse_request_args(
                "GET".into(),
                "https://example.test".into(),
                ["--timeout-ms".into(), "0".into()].into_iter(),
            )
            .is_err()
        );
        assert!(
            parse_request_args(
                "GET".into(),
                "https://example.test".into(),
                [
                    "--timeout-ms".into(),
                    "100".into(),
                    "--timeout-ms".into(),
                    "200".into(),
                ]
                .into_iter(),
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_malformed_or_conflicting_options() {
        assert!(
            parse_request_args(
                "GET".into(),
                "https://example.test".into(),
                ["--query".into(), "broken".into()].into_iter()
            )
            .is_err()
        );
        assert!(
            parse_request_args(
                "POST".into(),
                "https://example.test".into(),
                ["--body".into(), "a".into(), "--json".into(), "{}".into()].into_iter()
            )
            .is_err()
        );
    }
}
