use eframe::egui::{self, RichText};
use pocketfox_core::{HttpHeader, HttpResponse, parse_set_cookie_header};

pub(super) fn render(ui: &mut egui::Ui, response: &HttpResponse, values_visible: &mut bool) {
    let headers = response_cookie_headers(&response.headers);
    let sent = request_cookie_names(&response.request_headers);
    ui.label(RichText::new(format!("{} cookies sent with request", sent.len())).strong());
    if sent.is_empty() {
        ui.label("No Cookie header was sent.");
    } else {
        egui::Grid::new("request-cookies")
            .striped(true)
            .min_col_width(90.0)
            .show(ui, |ui| {
                ui.strong("Name");
                ui.strong("Value");
                ui.end_row();
                for name in sent {
                    ui.monospace(name);
                    ui.monospace("<redacted>");
                    ui.end_row();
                }
            });
    }
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{} cookies set by this response", headers.len())).strong());
        ui.checkbox(values_visible, "Show values");
    });
    if headers.is_empty() {
        ui.label("No Set-Cookie headers in this response.");
        return;
    }
    egui::ScrollArea::both().show(ui, |ui| {
        egui::Grid::new("response-cookies")
            .striped(true)
            .min_col_width(72.0)
            .show(ui, |ui| {
                for heading in ["Name", "Value", "Domain", "Path", "Expires", "Flags"] {
                    ui.strong(heading);
                }
                ui.end_row();
                for (index, header) in headers.iter().enumerate() {
                    match parse_set_cookie_header(header, &response.final_url) {
                        Ok(cookie) => {
                            ui.label(RichText::new(cookie.name).monospace());
                            ui.label(
                                RichText::new(cookie_value_for_display(
                                    &cookie.value,
                                    *values_visible,
                                ))
                                .monospace(),
                            );
                            let domain = if cookie.host_only {
                                format!("{} (host-only)", cookie.domain)
                            } else {
                                cookie.domain
                            };
                            ui.label(domain);
                            ui.label(cookie.path);
                            let expiry = cookie
                                .expires
                                .or_else(|| cookie.max_age.map(|age| format!("Max-Age={age}")))
                                .unwrap_or_else(|| "Session".into());
                            ui.label(expiry);
                            let mut flags = Vec::new();
                            if cookie.secure {
                                flags.push("Secure".to_owned());
                            }
                            if cookie.http_only {
                                flags.push("HttpOnly".to_owned());
                            }
                            if let Some(same_site) = cookie.same_site {
                                flags.push(format!("SameSite={same_site}"));
                            }
                            ui.label(if flags.is_empty() {
                                "—".into()
                            } else {
                                flags.join(" · ")
                            });
                        }
                        Err(_) => {
                            ui.label(format!("Set-Cookie {}", index + 1));
                            ui.label("••••••");
                            ui.label("Invalid cookie header");
                            ui.label("—");
                            ui.label("—");
                            ui.label("—");
                        }
                    }
                    ui.end_row();
                }
            });
    });
}

fn response_cookie_headers(headers: &[HttpHeader]) -> Vec<String> {
    headers
        .iter()
        .filter(|header| header.name.eq_ignore_ascii_case("set-cookie"))
        .map(|header| String::from_utf8_lossy(&header.value).into_owned())
        .collect()
}

fn request_cookie_names(headers: &[HttpHeader]) -> Vec<String> {
    headers
        .iter()
        .filter(|header| header.name.eq_ignore_ascii_case("cookie"))
        .flat_map(|header| {
            String::from_utf8_lossy(&header.value)
                .split(';')
                .filter_map(|pair| {
                    pair.trim()
                        .split_once('=')
                        .map(|(name, _)| name.trim().to_owned())
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn cookie_value_for_display(value: &str, visible: bool) -> &str {
    if visible { value } else { "••••••" }
}

#[cfg(test)]
mod tests {
    use super::{cookie_value_for_display, request_cookie_names, response_cookie_headers};
    use pocketfox_core::HttpHeader;

    #[test]
    fn response_cookie_headers_keeps_repeated_values_separate() {
        let headers = [
            HttpHeader::new("set-cookie", b"a=1".to_vec()),
            HttpHeader::new("Set-Cookie", b"b=2".to_vec()),
        ];
        assert_eq!(response_cookie_headers(&headers), ["a=1", "b=2"]);
    }

    #[test]
    fn request_cookie_diagnostics_show_names_without_values() {
        let headers = [HttpHeader::new(
            "Cookie",
            b"sid=<redacted>; theme=<redacted>".to_vec(),
        )];
        assert_eq!(request_cookie_names(&headers), ["sid", "theme"]);
    }

    #[test]
    fn cookie_values_are_masked_until_explicitly_revealed() {
        assert_eq!(cookie_value_for_display("secret-value", false), "••••••");
        assert_eq!(
            cookie_value_for_display("secret-value", true),
            "secret-value"
        );
    }
}
