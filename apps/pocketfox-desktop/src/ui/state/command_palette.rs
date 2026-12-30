use eframe::egui::Key;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::ui) enum Command {
    NewRequest,
    SaveRequest,
    SaveRequestAsNew,
    SendRequest,
    DryRun,
    CancelRequest,
    SearchWorkspace,
    ManageEnvironment,
    CloseRequestTab,
    ManageShortcuts,
    PreviousRequestTab,
    NextRequestTab,
    NetworkConsole,
}

pub(in crate::ui) struct CommandDefinition {
    pub(in crate::ui) command: Command,
    pub(in crate::ui) title: &'static str,
}

pub(in crate::ui) const COMMANDS: [CommandDefinition; 13] = [
    CommandDefinition {
        command: Command::NewRequest,
        title: "New request",
    },
    CommandDefinition {
        command: Command::SaveRequest,
        title: "Save request",
    },
    CommandDefinition {
        command: Command::SaveRequestAsNew,
        title: "Save request as new",
    },
    CommandDefinition {
        command: Command::SendRequest,
        title: "Send request",
    },
    CommandDefinition {
        command: Command::DryRun,
        title: "Dry Run",
    },
    CommandDefinition {
        command: Command::CancelRequest,
        title: "Cancel request",
    },
    CommandDefinition {
        command: Command::SearchWorkspace,
        title: "Search workspace",
    },
    CommandDefinition {
        command: Command::ManageEnvironment,
        title: "Manage environment",
    },
    CommandDefinition {
        command: Command::CloseRequestTab,
        title: "Close request tab",
    },
    CommandDefinition {
        command: Command::ManageShortcuts,
        title: "Keyboard shortcuts",
    },
    CommandDefinition {
        command: Command::PreviousRequestTab,
        title: "Previous request tab",
    },
    CommandDefinition {
        command: Command::NextRequestTab,
        title: "Next request tab",
    },
    CommandDefinition {
        command: Command::NetworkConsole,
        title: "Network Console",
    },
];

pub(in crate::ui) fn command_definitions() -> &'static [CommandDefinition] {
    &COMMANDS
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct ShortcutBinding {
    pub(in crate::ui) key: Key,
    pub(in crate::ui) shift: bool,
    pub(in crate::ui) alt: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct ShortcutMap(HashMap<Command, ShortcutBinding>);

impl Default for ShortcutMap {
    fn default() -> Self {
        Self(HashMap::from([
            (Command::NewRequest, binding(Key::N)),
            (Command::SaveRequest, binding(Key::S)),
            (Command::SendRequest, binding(Key::Enter)),
            (
                Command::DryRun,
                ShortcutBinding {
                    key: Key::R,
                    shift: true,
                    alt: false,
                },
            ),
            (
                Command::CancelRequest,
                ShortcutBinding {
                    key: Key::X,
                    shift: true,
                    alt: false,
                },
            ),
            (Command::SearchWorkspace, binding(Key::K)),
            (Command::CloseRequestTab, binding(Key::W)),
            (
                Command::PreviousRequestTab,
                ShortcutBinding {
                    key: Key::ArrowLeft,
                    shift: false,
                    alt: true,
                },
            ),
            (
                Command::NextRequestTab,
                ShortcutBinding {
                    key: Key::ArrowRight,
                    shift: false,
                    alt: true,
                },
            ),
            (
                Command::NetworkConsole,
                ShortcutBinding {
                    key: Key::C,
                    shift: true,
                    alt: false,
                },
            ),
        ]))
    }
}

impl ShortcutMap {
    pub(in crate::ui) fn binding(&self, command: Command) -> Option<ShortcutBinding> {
        self.0.get(&command).copied()
    }

    pub(in crate::ui) fn label(&self, command: Command) -> String {
        self.binding(command)
            .map(|binding| binding.label())
            .unwrap_or_default()
    }

    pub(in crate::ui) fn set(&mut self, command: Command, binding: ShortcutBinding) {
        self.0.insert(command, binding);
    }

    pub(in crate::ui) fn conflict(
        &self,
        command: Command,
        binding: ShortcutBinding,
    ) -> Option<Command> {
        self.0.iter().find_map(|(other, current)| {
            (*other != command && *current == binding).then_some(*other)
        })
    }

    pub(in crate::ui) fn session_value(&self) -> serde_json::Value {
        let mut rows = self.0.iter().collect::<Vec<_>>();
        rows.sort_by_key(|(command, _)| command_name(**command));
        serde_json::Value::Array(
            rows.into_iter()
                .map(|(command, binding)| {
                    serde_json::json!({
                        "command": command_name(*command),
                        "key": format!("{:?}", binding.key),
                        "shift": binding.shift,
                        "alt": binding.alt,
                    })
                })
                .collect(),
        )
    }

    pub(in crate::ui) fn from_session(value: Option<&serde_json::Value>) -> Result<Self, String> {
        let Some(value) = value else {
            return Ok(Self::default());
        };
        let rows = value.as_array().ok_or("saved shortcuts are not a list")?;
        let mut shortcuts = Self(HashMap::new());
        for row in rows {
            let command = row
                .get("command")
                .and_then(serde_json::Value::as_str)
                .and_then(parse_command_name)
                .ok_or("saved shortcut has an unknown command")?;
            let key_name = row
                .get("key")
                .and_then(serde_json::Value::as_str)
                .ok_or("saved shortcut has no key")?;
            let key = parse_key(key_name).ok_or("saved shortcut has an unknown key")?;
            let binding = ShortcutBinding {
                key,
                shift: row
                    .get("shift")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                alt: row
                    .get("alt")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            };
            if shortcuts.conflict(command, binding).is_some() {
                return Err("saved shortcuts contain a conflict".into());
            }
            shortcuts.set(command, binding);
        }
        Ok(shortcuts)
    }
}

impl ShortcutBinding {
    pub(in crate::ui) fn matches(self, key: Key, modifiers: eframe::egui::Modifiers) -> bool {
        key == self.key
            && (modifiers.command || modifiers.ctrl)
            && modifiers.shift == self.shift
            && modifiers.alt == self.alt
    }

    pub(in crate::ui) fn label(self) -> String {
        let prefix = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl+"
        };
        format!(
            "{prefix}{}{}{}",
            if self.shift { "Shift+" } else { "" },
            if self.alt { "Alt+" } else { "" },
            key_label(self.key)
        )
    }
}

fn binding(key: Key) -> ShortcutBinding {
    ShortcutBinding {
        key,
        shift: false,
        alt: false,
    }
}

fn key_label(key: Key) -> String {
    match key {
        Key::ArrowLeft => "←".into(),
        Key::ArrowRight => "→".into(),
        Key::Enter => "↵".into(),
        _ => format!("{:?}", key).replace("Num", ""),
    }
}

fn parse_key(name: &str) -> Option<Key> {
    let keys = [
        ("A", Key::A),
        ("B", Key::B),
        ("C", Key::C),
        ("D", Key::D),
        ("E", Key::E),
        ("F", Key::F),
        ("G", Key::G),
        ("H", Key::H),
        ("I", Key::I),
        ("J", Key::J),
        ("K", Key::K),
        ("L", Key::L),
        ("M", Key::M),
        ("N", Key::N),
        ("O", Key::O),
        ("P", Key::P),
        ("Q", Key::Q),
        ("R", Key::R),
        ("S", Key::S),
        ("T", Key::T),
        ("U", Key::U),
        ("V", Key::V),
        ("W", Key::W),
        ("X", Key::X),
        ("Y", Key::Y),
        ("Z", Key::Z),
        ("Enter", Key::Enter),
        ("Space", Key::Space),
        ("Tab", Key::Tab),
        ("Escape", Key::Escape),
        ("ArrowUp", Key::ArrowUp),
        ("ArrowDown", Key::ArrowDown),
        ("ArrowLeft", Key::ArrowLeft),
        ("ArrowRight", Key::ArrowRight),
    ];
    keys.into_iter()
        .find_map(|(label, key)| (label == name).then_some(key))
}

fn command_name(command: Command) -> &'static str {
    match command {
        Command::NewRequest => "new_request",
        Command::SaveRequest => "save_request",
        Command::SaveRequestAsNew => "save_request_as_new",
        Command::SendRequest => "send_request",
        Command::DryRun => "dry_run",
        Command::CancelRequest => "cancel_request",
        Command::SearchWorkspace => "search_workspace",
        Command::ManageEnvironment => "manage_environment",
        Command::CloseRequestTab => "close_request_tab",
        Command::ManageShortcuts => "manage_shortcuts",
        Command::PreviousRequestTab => "previous_request_tab",
        Command::NextRequestTab => "next_request_tab",
        Command::NetworkConsole => "network_console",
    }
}

fn parse_command_name(name: &str) -> Option<Command> {
    COMMANDS
        .iter()
        .find_map(|item| (command_name(item.command) == name).then_some(item.command))
}

#[derive(Default)]
pub(in crate::ui) struct CommandPaletteState {
    pub(in crate::ui) open: bool,
    pub(in crate::ui) focus_query: bool,
    pub(in crate::ui) query: String,
    pub(in crate::ui) selected_index: usize,
}

#[derive(Default)]
pub(in crate::ui) struct ShortcutSettingsState {
    pub(in crate::ui) open: bool,
    pub(in crate::ui) capture: Option<Command>,
    pub(in crate::ui) error: Option<String>,
}

pub(in crate::ui) fn filter_commands(
    query: &str,
    shortcuts: &ShortcutMap,
) -> Vec<CommandDefinition> {
    let query = query.trim().to_lowercase();
    let shortcut_query = normalize_shortcut(&query);
    COMMANDS
        .iter()
        .filter(|item| {
            query.is_empty()
                || item.title.to_lowercase().contains(&query)
                || normalize_shortcut(&shortcuts.label(item.command).to_lowercase())
                    .contains(&shortcut_query)
        })
        .map(|item| CommandDefinition {
            command: item.command,
            title: item.title,
        })
        .collect()
}

fn normalize_shortcut(value: &str) -> String {
    value
        .replace("ctrl+", "")
        .replace("cmd+", "")
        .replace(['⌘', '+'], "")
}

pub(in crate::ui) fn move_selection(current: usize, len: usize, direction: isize) -> usize {
    if len == 0 {
        return 0;
    }
    let current = current.min(len - 1);
    match direction {
        -1 => (current + len - 1) % len,
        1 => (current + 1) % len,
        _ => current.min(len - 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_filter_matches_names_and_current_shortcuts() {
        let shortcuts = ShortcutMap::default();
        assert_eq!(filter_commands(" save ", &shortcuts).len(), 2);
        assert_eq!(
            filter_commands("ctrl+k", &shortcuts)[0].command,
            Command::SearchWorkspace
        );
        assert!(filter_commands("no such command", &shortcuts).is_empty());
    }

    #[test]
    fn command_selection_wraps_and_handles_empty_results() {
        assert_eq!(move_selection(0, 3, -1), 2);
        assert_eq!(move_selection(2, 3, 1), 0);
        assert_eq!(move_selection(4, 3, 0), 2);
        assert_eq!(move_selection(0, 0, 1), 0);
    }

    #[test]
    fn shortcut_conflicts_are_detected_and_round_trip_through_session() {
        let mut shortcuts = ShortcutMap::default();
        let binding = ShortcutBinding {
            key: Key::Q,
            shift: true,
            alt: false,
        };
        shortcuts.set(Command::SaveRequest, binding);
        assert_eq!(
            shortcuts.conflict(Command::NewRequest, binding),
            Some(Command::SaveRequest)
        );
        assert_eq!(
            ShortcutMap::from_session(Some(&shortcuts.session_value())).unwrap(),
            shortcuts
        );
    }

    #[test]
    fn network_console_has_a_customizable_command_shift_c_shortcut() {
        let binding = ShortcutMap::default()
            .binding(Command::NetworkConsole)
            .unwrap();

        assert_eq!(binding.key, Key::C);
        assert!(binding.shift);
        assert!(!binding.alt);
        assert!(binding.matches(
            Key::C,
            eframe::egui::Modifiers {
                ctrl: true,
                shift: true,
                ..Default::default()
            }
        ));
    }
}
