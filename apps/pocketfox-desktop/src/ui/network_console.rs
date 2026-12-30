use eframe::egui::{self, Color32, RichText};
use pocketfox_core::{NetworkEvent, NetworkEventComponent, NetworkEventLevel};
use std::{collections::HashMap, fs::File, io::Write};

use super::{state::WorkbenchState, theme::MUTED};

pub(super) fn render(ui: &mut egui::Ui, state: &mut WorkbenchState) {
    let events = state.network_console_events();
    let visible_events = events
        .iter()
        .filter(|(_, _, event)| {
            (state.network_correlation_filter.trim().is_empty()
                || event
                    .correlation_id
                    .contains(state.network_correlation_filter.trim()))
                && (state.network_component_filter == "all"
                    || component_name(event.component) == state.network_component_filter)
                && (state.network_level_filter == "all"
                    || level_filter_name(event.level) == state.network_level_filter)
        })
        .cloned()
        .collect::<Vec<_>>();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Network Console").strong());
        ui.label(
            RichText::new(if visible_events.len() == events.len() {
                format!("{} events", events.len())
            } else {
                format!("{} of {} events", visible_events.len(), events.len())
            })
            .small()
            .color(MUTED),
        );
        if ui.button("Export JSONL").clicked() {
            let export = events
                .iter()
                .map(|(_, _, event)| event.clone())
                .collect::<Vec<_>>();
            match export_events(&export) {
                Ok(Some(path)) => {
                    state.network_console_notice = Some(format!("Exported {}", path.display()))
                }
                Ok(None) => state.network_console_notice = None,
                Err(error) => state.network_console_notice = Some(error),
            }
        }
        if ui.button("Clear").clicked() {
            state.clear_network_console();
        }
        if ui.button("×").on_hover_text("Close console").clicked() {
            state.network_console_open = false;
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Correlation ID");
        ui.add(
            egui::TextEdit::singleline(&mut state.network_correlation_filter)
                .hint_text("Filter events by execution ID")
                .desired_width(240.0),
        );
        egui::ComboBox::from_id_salt("network_console_component")
            .selected_text(format!("Component: {}", state.network_component_filter))
            .show_ui(ui, |ui| {
                for component in [
                    "all",
                    "validation",
                    "runner",
                    "script",
                    "assertion",
                    "transport",
                    "storage",
                ] {
                    ui.selectable_value(
                        &mut state.network_component_filter,
                        component.to_owned(),
                        component,
                    );
                }
            });
        egui::ComboBox::from_id_salt("network_console_level")
            .selected_text(format!("Level: {}", state.network_level_filter))
            .show_ui(ui, |ui| {
                for level in ["all", "info", "warning", "error"] {
                    ui.selectable_value(&mut state.network_level_filter, level.to_owned(), level);
                }
            });
        ui.label("Retention");
        let mut retention = state.network_retention_limit as u32;
        if ui
            .add(egui::Slider::new(&mut retention, 100..=10_000).step_by(100.0))
            .changed()
        {
            state.set_network_retention_limit(retention as usize);
        }
    });
    if let Some(notice) = &state.network_console_notice {
        ui.label(RichText::new(notice).small().color(MUTED));
    }
    if visible_events.is_empty() {
        ui.label(RichText::new("No matching events yet").color(MUTED));
    }
    egui::ScrollArea::vertical()
        .id_salt("network-console-events")
        .show(ui, |ui| {
            let mut occurrences = HashMap::new();
            for (document_id, request_name, event) in visible_events {
                let key = (
                    document_id,
                    event.timestamp_unix_ms,
                    event.correlation_id.clone(),
                    event.message.clone(),
                );
                let occurrence = occurrences.entry(key).or_insert(0usize);
                if render_event(ui, document_id, *occurrence, &request_name, &event) {
                    state.select_document(document_id);
                }
                *occurrence += 1;
            }
        });
}

fn render_event(
    ui: &mut egui::Ui,
    document_id: u64,
    occurrence: usize,
    request_name: &str,
    event: &NetworkEvent,
) -> bool {
    let level_color = match event.level {
        NetworkEventLevel::Info => Color32::from_rgb(130, 190, 220),
        NetworkEventLevel::Warning => Color32::from_rgb(242, 174, 82),
        NetworkEventLevel::Error => Color32::from_rgb(242, 122, 122),
    };
    let summary = format!(
        "{}  {}  {}  {} · {}",
        utc_time(event.timestamp_unix_ms),
        level_name(event.level),
        component_name(event.component),
        shorten(&event.message, 100),
        short_request_name(request_name),
    );
    let mut source_clicked = false;
    egui::CollapsingHeader::new(RichText::new(summary).color(level_color))
        .id_salt((
            "network-event",
            document_id,
            event.timestamp_unix_ms,
            &event.correlation_id,
            &event.message,
            occurrence,
        ))
        .show(ui, |ui| {
            ui.label(&event.message);
            source_clicked = ui
                .small_button(format!(
                    "Open request · {}",
                    short_request_name(request_name)
                ))
                .on_hover_text(request_name)
                .clicked();
            ui.label(
                RichText::new(format!("Correlation ID: {}", event.correlation_id)).monospace(),
            );
            for (name, value) in &event.fields {
                ui.label(
                    RichText::new(format!("{name}: {value}"))
                        .monospace()
                        .small(),
                );
            }
        });
    source_clicked
}

fn short_request_name(name: &str) -> String {
    shorten(name, 32)
}

fn shorten(value: &str, max: usize) -> String {
    if value.chars().count() > max {
        format!(
            "{}…",
            value
                .chars()
                .take(max.saturating_sub(1))
                .collect::<String>()
        )
    } else {
        value.to_owned()
    }
}

fn utc_time(timestamp_ms: u128) -> String {
    let seconds = timestamp_ms / 1000;
    format!(
        "{:02}:{:02}:{:02}.{:03} UTC",
        (seconds / 3600) % 24,
        (seconds / 60) % 60,
        seconds % 60,
        timestamp_ms % 1000,
    )
}

fn export_events(events: &[NetworkEvent]) -> Result<Option<std::path::PathBuf>, String> {
    let Some(path) = rfd::FileDialog::new()
        .set_file_name("pocketfox-network-events.jsonl")
        .save_file()
    else {
        return Ok(None);
    };
    let mut file =
        File::create(&path).map_err(|error| format!("Could not create export: {error}"))?;
    for event in events {
        serde_json::to_writer(&mut file, &event.to_json())
            .map_err(|error| format!("Could not serialize event: {error}"))?;
        file.write_all(b"\n")
            .map_err(|error| format!("Could not write export: {error}"))?;
    }
    Ok(Some(path))
}

fn level_name(level: NetworkEventLevel) -> &'static str {
    match level {
        NetworkEventLevel::Info => "INFO",
        NetworkEventLevel::Warning => "WARN",
        NetworkEventLevel::Error => "ERROR",
    }
}

fn level_filter_name(level: NetworkEventLevel) -> &'static str {
    match level {
        NetworkEventLevel::Info => "info",
        NetworkEventLevel::Warning => "warning",
        NetworkEventLevel::Error => "error",
    }
}

fn component_name(component: NetworkEventComponent) -> &'static str {
    match component {
        NetworkEventComponent::Runner => "runner",
        NetworkEventComponent::Validation => "validation",
        NetworkEventComponent::Script => "script",
        NetworkEventComponent::Assertion => "assertion",
        NetworkEventComponent::Transport => "transport",
        NetworkEventComponent::Storage => "storage",
    }
}

#[cfg(test)]
mod tests {
    use super::{shorten, utc_time};

    #[test]
    fn event_time_is_readable_across_midnight() {
        assert_eq!(utc_time(0), "00:00:00.000 UTC");
        assert_eq!(utc_time(86_399_123), "23:59:59.123 UTC");
        assert_eq!(utc_time(86_400_007), "00:00:00.007 UTC");
    }

    #[test]
    fn event_summary_shortens_unicode_without_splitting_characters() {
        assert_eq!(shorten("Запрос", 6), "Запрос");
        assert_eq!(shorten("Запрос", 4), "Зап…");
    }
}
