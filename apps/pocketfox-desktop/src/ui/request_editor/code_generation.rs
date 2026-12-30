use eframe::egui::{self, RichText};
use pocketfox_core::{CodeTarget, RequestPreview, generate_request_code};

use crate::ui::{state::WorkbenchState, theme::MUTED};

pub(super) fn render(context: &egui::Context, workbench: &mut WorkbenchState) {
    let document = workbench.active_document_mut();
    if !document.code_generation_open {
        return;
    }

    let mut open = true;
    if !egui::Popup::is_any_open(context)
        && context.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        open = false;
    }
    let width = (context.content_rect().width() - 32.0).clamp(220.0, 400.0);
    egui::Window::new("Code snippet")
        .id(egui::Id::unique("generate-code-panel"))
        .anchor(egui::Align2::RIGHT_TOP, [-8.0, 48.0])
        .default_width(width)
        .min_width(width.min(220.0))
        .max_width(width)
        .collapsible(false)
        .movable(false)
        .open(&mut open)
        .show(context, |ui| {
            ui.set_min_height((context.content_rect().height() - 120.0).max(80.0));
            ui.horizontal_wrapped(|ui| {
                ui.label("Target");
                egui::ComboBox::from_id_salt("code-generation-target")
                    .selected_text(document.code_generation_target.profile())
                    .show_ui(ui, |ui| {
                        for target in CodeTarget::ALL {
                            ui.selectable_value(
                                &mut document.code_generation_target,
                                target,
                                target.profile(),
                            );
                        }
                    });
                ui.checkbox(
                    &mut document.code_generation_reveal,
                    "Reveal protected values",
                );
            });
            ui.label(
                RichText::new(
                    "The snippet is generated from the prepared request and is never sent.",
                )
                .small()
                .color(MUTED),
            );
            ui.separator();

            match prepared_preview(document, document.code_generation_reveal) {
                Ok(preview) => {
                    let generated =
                        generate_request_code(&preview, document.code_generation_target);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(generated.profile).strong());
                        if ui
                            .button(if document.code_generation_reveal {
                                "Copy revealed code"
                            } else {
                                "Copy code"
                            })
                            .clicked()
                        {
                            ui.ctx().copy_text(generated.code.clone());
                        }
                    });
                    if !generated.required_inputs.is_empty() {
                        ui.label(format!(
                            "Replace required inputs: {}",
                            generated.required_inputs.join(", ")
                        ));
                    }
                    egui::ScrollArea::vertical()
                        .max_height((context.content_rect().height() - 180.0).clamp(60.0, 700.0))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(generated.code).monospace())
                                    .selectable(true),
                            );
                            for warning in generated.warnings {
                                ui.colored_label(egui::Color32::YELLOW, warning);
                            }
                        });
                }
                Err(error) => {
                    ui.colored_label(egui::Color32::LIGHT_RED, error);
                }
            }
        });
    document.code_generation_open = open;
}

fn prepared_preview(
    document: &mut crate::ui::state::RequestDocument,
    reveal: bool,
) -> Result<RequestPreview, String> {
    let mut prepared = document.prepare_http_request()?;
    document.apply_transport_settings(&mut prepared.request);
    Ok(RequestPreview::from_prepared_with_reveal(&prepared, reveal))
}
