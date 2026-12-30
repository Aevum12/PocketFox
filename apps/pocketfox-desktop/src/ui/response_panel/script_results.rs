use eframe::egui::{self, Color32, RichText};
use pocketfox_core::{ScriptExecutionResult, ScriptStage, ScriptTestResult};

use super::super::state::RequestDocument;
use super::super::theme::MUTED;

pub(super) fn render(
    ui: &mut egui::Ui,
    state: &RequestDocument,
) -> Option<(pocketfox_core::ScriptStage, usize)> {
    let mut navigation = None;
    if let Some(result) = &state.script_result {
        match result {
            Ok(result) => render_result(ui, "Script", result),
            Err(error) => {
                ui.colored_label(Color32::from_rgb(242, 122, 122), error);
                if ui.button("Edit script").clicked() {
                    let stage = match state.last_script_stage {
                        super::super::state::ScriptStage::PreRequest => ScriptStage::PreRequest,
                        super::super::state::ScriptStage::PostResponse => ScriptStage::PostResponse,
                    };
                    navigation = Some((stage, script_error_line(error)));
                }
            }
        }
    }
    if let Some(execution) = &state.script_execution {
        if let Some(result) = &execution.pre_request {
            render_result(ui, "Pre-request", result);
        }
        if let Some(result) = &execution.post_response {
            render_result(ui, "Post-response", result);
        }
        if let Some(error) = &execution.script_error {
            let stage = match error.stage {
                ScriptStage::PreRequest => "Pre-request",
                ScriptStage::PostResponse => "Post-response",
            };
            ui.colored_label(
                Color32::from_rgb(242, 122, 122),
                format!("{stage} script: {}", error.error),
            );
            if ui.button("Edit script").clicked() {
                navigation = Some((error.stage, script_error_line(&error.error.to_string())));
            }
        }
    }
    navigation
}

fn script_error_line(message: &str) -> usize {
    message
        .split("eval_script:")
        .skip(1)
        .filter_map(|part| part.split(':').next()?.parse::<usize>().ok())
        .find(|line| *line > 0)
        .unwrap_or(1)
}

fn render_result(ui: &mut egui::Ui, stage: &str, result: &ScriptExecutionResult) {
    ui.strong(stage);
    ui.label(
        RichText::new(format!("{} ms", result.elapsed.as_millis()))
            .small()
            .color(MUTED),
    );
    for test in &result.tests {
        let (mark, color) = if test.passed {
            ("✓", Color32::from_rgb(90, 190, 125))
        } else {
            ("✕", Color32::from_rgb(242, 122, 122))
        };
        ui.colored_label(color, format!("{mark} {}", test.name));
        if let Some(error) = &test.error {
            ui.label(RichText::new(error).small().color(MUTED));
        }
    }
    for line in &result.console {
        ui.monospace(line);
    }
    if result.output_truncated {
        ui.colored_label(
            Color32::from_rgb(242, 174, 82),
            "Script output was truncated at the configured limit.",
        );
    }
}

pub(super) fn test_counts(tests: &[ScriptTestResult]) -> (usize, usize) {
    (tests.iter().filter(|test| test.passed).count(), tests.len())
}

pub(super) fn script_test_counts(state: &RequestDocument) -> (usize, usize) {
    let mut passed = 0;
    let mut total = 0;
    let mut add_result = |result: &ScriptExecutionResult| {
        let (result_passed, result_total) = test_counts(&result.tests);
        passed += result_passed;
        total += result_total;
    };
    if let Some(Ok(result)) = &state.script_result {
        add_result(result);
    }
    if let Some(execution) = &state.script_execution {
        if let Some(result) = &execution.pre_request {
            add_result(result);
        }
        if let Some(result) = &execution.post_response {
            add_result(result);
        }
    }
    (passed, total)
}

#[cfg(test)]
mod tests {
    use super::script_error_line;

    #[test]
    fn error_navigation_uses_the_script_line_or_the_start() {
        assert_eq!(script_error_line("Error\n at eval_script:12:4"), 12);
        assert_eq!(script_error_line("Execution timed out"), 1);
        assert_eq!(script_error_line("eval_script:0:1"), 1);
    }
}
