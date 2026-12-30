use super::{Command, WorkbenchState};

impl WorkbenchState {
    pub(in crate::ui) fn open_command_palette(&mut self) {
        self.command_palette.open = true;
        self.command_palette.focus_query = true;
        self.command_palette.query.clear();
        self.command_palette.selected_index = 0;
    }

    pub(in crate::ui) fn run_command(&mut self, command: Command) {
        match command {
            Command::NewRequest => self.new_document(),
            Command::SaveRequest => self.save_active(),
            Command::SaveRequestAsNew => self.open_save_dialog(),
            Command::SendRequest => self.send(),
            Command::DryRun => {
                let document = self.active_document_mut();
                document.dry_run_open = true;
                document.dry_run_reveal = false;
            }
            Command::CancelRequest => self.cancel_request(),
            Command::SearchWorkspace => self.open_workspace_search(),
            Command::ManageEnvironment => {
                if self.active_request_is_saved() {
                    self.open_environment_editor();
                } else {
                    self.workspace_error = Some("Open a saved collection request first".into());
                }
            }
            Command::CloseRequestTab => self.request_close_document(self.id),
            Command::ManageShortcuts => {
                self.shortcut_settings.open = true;
                self.shortcut_settings.error = None;
            }
            Command::PreviousRequestTab => self.select_adjacent_document(-1),
            Command::NextRequestTab => self.select_adjacent_document(1),
            Command::NetworkConsole => self.network_console_open = true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Command, WorkbenchState};
    use pocketfox_core::Application;

    #[test]
    fn palette_open_resets_query_and_focuses_input() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.command_palette.query = "old query".into();
        state.open_command_palette();
        assert!(state.command_palette.open);
        assert!(state.command_palette.focus_query);
        assert!(state.command_palette.query.is_empty());
    }

    #[test]
    fn search_command_opens_workspace_search() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.run_command(Command::SearchWorkspace);
        assert!(state.workspace_search.open);
        assert!(state.workspace_search.focus_query);
    }

    #[test]
    fn dry_run_command_opens_redacted_preview() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.active_document_mut().dry_run_reveal = true;
        state.run_command(Command::DryRun);
        assert!(state.active_document_mut().dry_run_open);
        assert!(!state.active_document_mut().dry_run_reveal);
    }

    #[test]
    fn network_console_command_opens_the_docked_panel() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.run_command(Command::NetworkConsole);
        assert!(state.network_console_open);
    }
}
