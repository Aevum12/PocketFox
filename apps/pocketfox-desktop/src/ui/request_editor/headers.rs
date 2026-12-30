use eframe::egui::{self, Color32, RichText};
use pocketfox_core::{HttpHeader, HttpRequest, NameValue};

use super::{super::state::RequestDocument, fields::edit_fields};

pub(super) fn render(ui: &mut egui::Ui, state: &mut RequestDocument) {
    let (headers, bulk_edit, bulk_text) = (
        &mut state.headers,
        &mut state.headers_bulk_edit,
        &mut state.headers_bulk_text,
    );
    edit_fields(
        ui,
        headers,
        bulk_edit,
        bulk_text,
        "Request Headers",
        "headers",
    );

    if state.url_input.trim().is_empty() {
        return;
    }
    match state.prepare_http_request() {
        Ok(prepared) => {
            if let Some(warning) = &prepared.content_type_warning {
                ui.colored_label(
                    Color32::from_rgb(242, 174, 82),
                    format!("Content-Type warning: {warning}"),
                );
            }
            for warning in header_conflicts(&prepared.request) {
                ui.colored_label(
                    Color32::from_rgb(242, 174, 82),
                    format!("Request header warning: {warning}"),
                );
            }
            let generated = generated_headers(
                &prepared.request.headers,
                &state.headers,
                &state.sensitive_headers_text,
            );
            if !generated.is_empty() {
                egui::CollapsingHeader::new(format!("Generated headers ({})", generated.len()))
                    .default_open(false)
                    .show(ui, |ui| {
                        for (name, value) in generated {
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [180.0, 22.0],
                                    egui::Label::new(
                                        RichText::new(name).color(Color32::from_rgb(121, 175, 230)),
                                    ),
                                );
                                ui.label(value);
                            });
                        }
                    });
            }
        }
        Err(error) => {
            ui.colored_label(
                Color32::from_rgb(242, 122, 122),
                format!("Request cannot be prepared: {error}"),
            );
        }
    }
}

fn header_conflicts(request: &HttpRequest) -> Vec<String> {
    let mut warnings = Vec::new();
    let authorization_headers: Vec<_> = request
        .headers
        .iter()
        .filter(|header| header.enabled && header.name.eq_ignore_ascii_case("authorization"))
        .collect();
    if authorization_headers.len() > 1 {
        warnings.push("multiple Authorization headers are enabled".to_owned());
    }

    let host_headers: Vec<_> = request
        .headers
        .iter()
        .filter(|header| header.enabled && header.name.eq_ignore_ascii_case("host"))
        .collect();
    if host_headers.len() > 1 {
        warnings.push("multiple Host headers are enabled".to_owned());
    } else if let Some(host) = host_headers.first()
        && !host_matches_url(&String::from_utf8_lossy(&host.value), &request.url)
    {
        warnings.push(format!(
            "Host `{}` does not match the request URL authority",
            String::from_utf8_lossy(&host.value)
        ));
    }

    let content_length_headers: Vec<_> = request
        .headers
        .iter()
        .filter(|header| header.enabled && header.name.eq_ignore_ascii_case("content-length"))
        .collect();
    if content_length_headers.len() > 1 {
        warnings.push("multiple Content-Length headers are enabled".to_owned());
    } else if let Some(header) = content_length_headers.first() {
        let value = String::from_utf8_lossy(&header.value);
        match expected_body_length(request) {
            Some(expected) => match value.trim().parse::<u64>() {
                Ok(actual) if actual == expected => {}
                Ok(actual) => warnings.push(format!(
                    "Content-Length is {actual}, but the prepared request body is {expected} bytes"
                )),
                Err(_) => warnings.push("Content-Length is not a valid byte count".to_owned()),
            },
            None => warnings.push(
                "manual Content-Length cannot be verified for the encoded multipart body".into(),
            ),
        }
    }
    warnings
}

fn expected_body_length(request: &HttpRequest) -> Option<u64> {
    if request.multipart.is_some() {
        None
    } else if let Some(file) = &request.file_body {
        Some(file.size_bytes)
    } else {
        Some(
            request
                .body
                .as_ref()
                .map(|body| body.0.len() as u64)
                .unwrap_or_default(),
        )
    }
}

fn host_matches_url(host: &str, url: &str) -> bool {
    let Some((scheme, remainder)) = url.split_once("://") else {
        return false;
    };
    let url_authority = remainder
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default();
    if url_authority.is_empty() {
        return false;
    }
    normalize_authority(url_authority, scheme) == normalize_authority(host, scheme)
}

fn normalize_authority(authority: &str, scheme: &str) -> String {
    let mut authority = authority.trim().to_ascii_lowercase();
    let default_port = match scheme.to_ascii_lowercase().as_str() {
        "http" => Some(":80"),
        "https" => Some(":443"),
        _ => None,
    };
    if let Some(default_port) = default_port
        && authority.ends_with(default_port)
    {
        authority.truncate(authority.len() - default_port.len());
    }
    authority
}

fn generated_headers(
    effective: &[HttpHeader],
    user_headers: &[NameValue],
    additional_sensitive: &str,
) -> Vec<(String, String)> {
    effective
        .iter()
        .filter(|header| {
            !user_headers.iter().any(|user| {
                user.enabled
                    && user.name.eq_ignore_ascii_case(&header.name)
                    && user.value.as_bytes() == header.value
            })
        })
        .map(|header| {
            let sensitive = is_sensitive_header(&header.name, additional_sensitive);
            let value = if sensitive {
                "<redacted>".to_owned()
            } else {
                String::from_utf8_lossy(&header.value).into_owned()
            };
            (header.name.clone(), value)
        })
        .collect()
}

fn is_sensitive_header(name: &str, additional_sensitive: &str) -> bool {
    ["authorization", "proxy-authorization", "cookie", "cookie2"]
        .iter()
        .any(|sensitive| name.eq_ignore_ascii_case(sensitive))
        || additional_sensitive
            .split(',')
            .map(str::trim)
            .filter(|sensitive| !sensitive.is_empty())
            .any(|sensitive| name.eq_ignore_ascii_case(sensitive))
}

#[cfg(test)]
mod tests {
    use super::{generated_headers, header_conflicts};
    use pocketfox_core::{
        HttpHeader, HttpMethod, HttpRequest, NameValue, RequestBody, RequestFileBody,
    };

    #[test]
    fn generated_headers_are_separated_from_user_fields_and_secrets_are_masked() {
        let effective = vec![
            HttpHeader::new("X-Manual", b"visible".to_vec()),
            HttpHeader::new("Content-Type", b"application/json".to_vec()),
            HttpHeader::new("Authorization", b"Bearer token".to_vec()),
            HttpHeader::new("X-Workspace-Key", b"workspace-secret".to_vec()),
        ];
        let user_headers = vec![NameValue::new("x-manual", "visible")];

        let generated = generated_headers(&effective, &user_headers, "X-Workspace-Key");

        assert_eq!(
            generated,
            [
                ("Content-Type".into(), "application/json".into()),
                ("Authorization".into(), "<redacted>".into()),
                ("X-Workspace-Key".into(), "<redacted>".into()),
            ]
        );
    }

    #[test]
    fn host_header_matches_normalized_url_authority() {
        let mut request = HttpRequest::new(HttpMethod::Get, "https://api.example.test/v1");
        request
            .headers
            .push(HttpHeader::new("Host", b"API.EXAMPLE.TEST:443".to_vec()));

        assert!(header_conflicts(&request).is_empty());

        request.headers[0].value = b"other.example.test".to_vec();
        assert!(header_conflicts(&request)[0].contains("does not match"));

        request.headers[0].enabled = false;
        assert!(header_conflicts(&request).is_empty());
    }

    #[test]
    fn multiple_authorization_headers_are_reported_and_disabled_rows_are_ignored() {
        let mut request = HttpRequest::new(HttpMethod::Get, "https://api.example.test");
        request
            .headers
            .push(HttpHeader::new("Authorization", b"Bearer one".to_vec()));
        request
            .headers
            .push(HttpHeader::new("authorization", b"Bearer two".to_vec()));

        assert!(
            header_conflicts(&request)
                .iter()
                .any(|warning| warning == "multiple Authorization headers are enabled")
        );

        request.headers[1].enabled = false;
        assert!(header_conflicts(&request).is_empty());
    }

    #[test]
    fn content_length_is_checked_against_prepared_body_bytes() {
        let mut request = HttpRequest::new(HttpMethod::Post, "https://api.example.test");
        request.body = Some(RequestBody(b"{}".to_vec()));
        request
            .headers
            .push(HttpHeader::new("Content-Length", b"1".to_vec()));

        assert!(header_conflicts(&request)[0].contains("prepared request body is 2 bytes"));

        request.headers[0].value = b"2".to_vec();
        assert!(header_conflicts(&request).is_empty());

        request.headers[0].value = b"two".to_vec();
        assert!(header_conflicts(&request)[0].contains("not a valid byte count"));

        request.headers[0].enabled = false;
        assert!(header_conflicts(&request).is_empty());
    }

    #[test]
    fn multipart_content_length_is_flagged_as_unverifiable() {
        let mut request = HttpRequest::new(HttpMethod::Post, "https://api.example.test");
        request.multipart = Some(pocketfox_core::MultipartRequest { parts: vec![] });
        request
            .headers
            .push(HttpHeader::new("Content-Length", b"10".to_vec()));

        assert!(header_conflicts(&request)[0].contains("cannot be verified"));
    }

    #[test]
    fn binary_content_length_uses_the_known_file_size_and_duplicates_are_reported() {
        let mut request = HttpRequest::new(HttpMethod::Post, "https://api.example.test");
        request.file_body = Some(RequestFileBody {
            path: "upload.bin".into(),
            size_bytes: 37,
            content_type: "application/octet-stream".into(),
        });
        request
            .headers
            .push(HttpHeader::new("content-length", b"37".to_vec()));
        assert!(header_conflicts(&request).is_empty());

        request
            .headers
            .push(HttpHeader::new("Content-Length", b"37".to_vec()));
        assert!(header_conflicts(&request)[0].contains("multiple Content-Length"));

        request
            .headers
            .push(HttpHeader::new("Host", b"one".to_vec()));
        request
            .headers
            .push(HttpHeader::new("host", b"two".to_vec()));
        assert!(header_conflicts(&request).contains(&"multiple Host headers are enabled".into()));
    }
}
