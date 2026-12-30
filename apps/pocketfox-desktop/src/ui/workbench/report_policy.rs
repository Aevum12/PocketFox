use eframe::egui::{self, Color32};
use pocketfox_core::RunReportPolicy;

pub(super) fn render(ui: &mut egui::Ui, policy: &mut RunReportPolicy) {
    ui.collapsing("Sensitive report data · omitted by default", |ui| {
        ui.checkbox(&mut policy.include_request_body, "Include request body");
        ui.checkbox(&mut policy.include_response_body, "Include response body");
        ui.checkbox(&mut policy.include_headers, "Include request and response headers");
        if policy.include_headers {
            let mut excluded_headers = policy.excluded_headers.join("\n");
            ui.label("Exclude headers (one name per line)");
            if ui
                .add(
                    egui::TextEdit::multiline(&mut excluded_headers)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                )
                .changed()
            {
                policy.excluded_headers = excluded_headers
                    .lines()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
        }
        ui.checkbox(&mut policy.include_variables, "Include variable values");
        if policy.includes_sensitive_data() {
            ui.colored_label(
                Color32::from_rgb(246, 196, 96),
                "Warning: selected data may contain credentials or tokens. Body/header bytes are Base64 encoded, not encrypted. File and multipart contents are not embedded.",
            );
            ui.checkbox(
                &mut policy.reveal_sensitive,
                "I understand; include selected sensitive data in the report",
            );
        } else {
            policy.reveal_sensitive = false;
        }
    });
}
