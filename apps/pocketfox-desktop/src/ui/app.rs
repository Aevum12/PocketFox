use eframe::egui;
use pocketfox_core::{
    Application, DesktopInstanceLock, default_workspace_path, lock_desktop_workspace,
    open_or_create_workspace,
};

use super::{state::WorkbenchState, theme, workbench};

pub fn run() -> eframe::Result {
    let viewport = egui::ViewportBuilder::default()
        .with_maximized(true)
        .with_icon(super::icon::window_icon());
    #[cfg(target_os = "macos")]
    let viewport = viewport
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false);
    eframe::run_native(
        "PocketFox",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(|creation_context| {
            theme::apply(&creation_context.egui_ctx);
            let application = Application::new()
                .map_err(|error| -> Box<dyn std::error::Error + Send + Sync> { Box::new(error) })?;
            let workspace_path = default_workspace_path();
            #[cfg(feature = "ui-inspection")]
            let workspace_path = if std::env::var_os("EGUI_INSPECTION").is_some() {
                std::env::var_os("POCKETFOX_INSPECTION_WORKSPACE")
                    .map(std::path::PathBuf::from)
                    .or(workspace_path)
            } else {
                workspace_path
            };
            let workspace = workspace_path
                .ok_or_else(|| "home directory is not set".to_owned())
                .and_then(open_or_create_workspace)
                .map_err(std::io::Error::other)?;
            let instance_lock =
                lock_desktop_workspace(&workspace.root).map_err(std::io::Error::other)?;
            let mut state = WorkbenchState::with_workspace(application, Ok(workspace));
            state.restore_local_session();
            Ok(Box::new(DesktopApp {
                state,
                _instance_lock: instance_lock,
            }))
        }),
    )
}

struct DesktopApp {
    state: WorkbenchState,
    _instance_lock: DesktopInstanceLock,
}

impl eframe::App for DesktopApp {
    fn logic(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(feature = "ui-inspection")]
        if std::env::var_os("EGUI_INSPECTION").is_some() {
            context.request_repaint_after(std::time::Duration::from_millis(250));
        }
        self.state.poll_request(context);
        self.state.poll_local_session_save(context);
        self.state.poll_external_request_changes(context);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        #[cfg(feature = "ui-inspection")]
        if std::env::var_os("EGUI_INSPECTION").is_some() {
            inspection_fullscreen_shortcut(ui.ctx());
        }
        workbench::render(ui, &mut self.state);
    }

    fn on_exit(&mut self) {
        self.state.flush_local_session_save();
    }
}

#[cfg(feature = "ui-inspection")]
fn inspection_fullscreen_shortcut(context: &egui::Context) {
    let fullscreen = context.input_mut(|input| {
        input
            .consume_key(egui::Modifiers::NONE, egui::Key::F11)
            .then(|| input.viewport().fullscreen)
    });
    if let Some(fullscreen) = fullscreen {
        eprintln!("PocketFox inspection fullscreen before toggle: {fullscreen:?}");
        context.send_viewport_cmd(egui::ViewportCommand::Fullscreen(
            !fullscreen.unwrap_or(false),
        ));
    }
}

#[cfg(all(test, feature = "ui-inspection"))]
mod inspection_tests {
    use super::*;

    #[test]
    fn fullscreen_shortcut_uses_reported_window_state() {
        for fullscreen in [false, true] {
            let context = egui::Context::default();
            let mut input = egui::RawInput::default();
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .fullscreen = Some(fullscreen);
            input.events.push(egui::Event::Key {
                key: egui::Key::F11,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            let output = context.run_ui(input, |ui| inspection_fullscreen_shortcut(ui.ctx()));
            assert!(output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|command| matches!(command, &egui::ViewportCommand::Fullscreen(value) if value != fullscreen)));
            output.drop_without_applying_deltas();
        }
    }
}
