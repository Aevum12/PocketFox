use crate::ui::state::ManualResponseExampleEditor;
use eframe::egui::{self, RichText};

pub(super) fn render(ui: &mut egui::Ui, editor: &mut ManualResponseExampleEditor) {
    ui.separator();
    ui.label(RichText::new("Manual response").strong());
    ui.horizontal(|ui| {
        ui.label("Status");
        ui.add(
            egui::TextEdit::singleline(&mut editor.status)
                .desired_width(60.0)
                .hint_text("200"),
        );
        ui.label("Reason");
        ui.add(
            egui::TextEdit::singleline(&mut editor.reason)
                .desired_width(180.0)
                .hint_text("OK"),
        );
        ui.label("HTTP version");
        ui.add(
            egui::TextEdit::singleline(&mut editor.version)
                .desired_width(90.0)
                .hint_text("HTTP/1.1"),
        );
    });
    ui.label("Response headers");
    let mut remove_header = None;
    for (index, header) in editor.headers.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.checkbox(&mut header.enabled, "");
            ui.add(
                egui::TextEdit::singleline(&mut header.name)
                    .desired_width(150.0)
                    .hint_text("Header"),
            );
            ui.add(
                egui::TextEdit::singleline(&mut header.value)
                    .desired_width(240.0)
                    .hint_text("Value"),
            );
            if ui.small_button("×").clicked() {
                remove_header = Some(index);
            }
        });
    }
    if let Some(index) = remove_header {
        editor.headers.remove(index);
    }
    if ui.small_button("Add header").clicked() {
        editor.headers.push(pocketfox_core::NameValue::new("", ""));
    }

    ui.label("Response body");
    if let Some(path) = editor
        .body_file
        .as_ref()
        .map(|path| path.display().to_string())
    {
        ui.horizontal(|ui| {
            ui.label(path);
            if ui.small_button("Use text body").clicked() {
                editor.body_file = None;
            }
        });
    } else {
        ui.add(
            egui::TextEdit::multiline(&mut editor.body_text)
                .code_editor()
                .desired_rows(7)
                .desired_width(f32::INFINITY)
                .hint_text("Response body"),
        );
    }
    if ui.button("Choose body file…").clicked()
        && let Some(path) = rfd::FileDialog::new().pick_file()
    {
        editor.body_file = Some(path);
    }
}

pub(super) fn parse_manual_status(value: &str) -> Result<u16, String> {
    let status = value
        .trim()
        .parse::<u16>()
        .map_err(|_| "Status must be a number from 100 to 599".to_owned())?;
    if (100..=599).contains(&status) {
        Ok(status)
    } else {
        Err("Status must be a number from 100 to 599".to_owned())
    }
}

pub(super) fn manual_response_draft(
    editor: &ManualResponseExampleEditor,
) -> Result<pocketfox_core::ManualExampleResponseDraft, String> {
    let body = match &editor.body_file {
        Some(path) => std::fs::read(path).map_err(|error| {
            format!(
                "Could not read response body file {}: {error}",
                path.display()
            )
        })?,
        None => editor.body_text.as_bytes().to_vec(),
    };
    Ok(pocketfox_core::ManualExampleResponseDraft {
        status: parse_manual_status(&editor.status)?,
        reason: (!editor.reason.trim().is_empty()).then(|| editor.reason.trim().to_owned()),
        version: editor.version.trim().to_owned(),
        headers: editor
            .headers
            .iter()
            .filter(|header| header.enabled && !header.name.trim().is_empty())
            .map(|header| {
                pocketfox_core::HttpHeader::new(
                    header.name.trim(),
                    header.value.as_bytes().to_vec(),
                )
            })
            .collect(),
        body,
    })
}

pub(super) fn response_body_size(editor: &ManualResponseExampleEditor) -> std::io::Result<u64> {
    match &editor.body_file {
        Some(path) => std::fs::metadata(path).map(|metadata| metadata.len()),
        None => Ok(editor.body_text.len() as u64),
    }
}

#[cfg(test)]
mod tests {
    use super::{manual_response_draft, parse_manual_status};
    use crate::ui::state::ManualResponseExampleEditor;

    #[test]
    fn manual_response_status_accepts_only_http_status_range() {
        assert_eq!(parse_manual_status("200"), Ok(200));
        assert_eq!(parse_manual_status(" 404 "), Ok(404));
        assert!(parse_manual_status("99").is_err());
        assert!(parse_manual_status("600").is_err());
        assert!(parse_manual_status("success").is_err());
    }

    #[test]
    fn manual_response_keeps_repeated_headers_and_text_body() {
        let mut disabled = pocketfox_core::NameValue::new("X-Ignored", "disabled");
        disabled.enabled = false;
        let editor = ManualResponseExampleEditor {
            headers: vec![
                pocketfox_core::NameValue::new("Set-Cookie", "a=1"),
                pocketfox_core::NameValue::new("Set-Cookie", "b=2"),
                disabled,
            ],
            body_text: "{\"ok\":true}".into(),
            ..Default::default()
        };

        let response = manual_response_draft(&editor).unwrap();

        assert_eq!(response.status, 200);
        assert_eq!(response.version, "HTTP/1.1");
        assert_eq!(response.body, b"{\"ok\":true}");
        assert_eq!(response.headers.len(), 2);
        assert_eq!(response.headers[0].value, b"a=1");
        assert_eq!(response.headers[1].value, b"b=2");
    }

    #[test]
    fn manual_response_reads_selected_body_file_as_exact_bytes() {
        use std::{fs, time::SystemTime};

        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("pocketfox-manual-example-{nonce}.bin"));
        let body = [0, 255, 13, 10, 65];
        fs::write(&path, body).unwrap();
        let editor = ManualResponseExampleEditor {
            body_file: Some(path.clone()),
            ..Default::default()
        };

        let response = manual_response_draft(&editor).unwrap();

        fs::remove_file(path).unwrap();
        assert_eq!(response.body, body);
    }
}
