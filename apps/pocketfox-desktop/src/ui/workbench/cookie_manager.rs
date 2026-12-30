use eframe::egui::{self, RichText};
use pocketfox_core::HttpCookie;

use super::super::state::cookies::{CookieDraft, cookie_value, filtered_cookies};
use super::super::{
    state::{CookieAction, WorkbenchState},
    theme::{MUTED, text_edit},
};

pub(super) fn render(context: &egui::Context, state: &mut WorkbenchState) {
    if !state.cookie_manager.open {
        return;
    }
    if state.cookie_manager.confirm_clear_all || state.cookie_manager.editor.is_some() {
        render_cookie_subdialog(context, state);
        return;
    }

    let mut action = None;
    let mut open = state.cookie_manager.open;
    egui::Modal::new(egui::Id::unique("cookie-session"))
        .frame(super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 96.0).clamp(200.0, 820.0));
            ui.horizontal(|ui| {
                ui.heading("Cookie session");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        open = false;
                    }
                });
            });
            if state.cookie_manager.editor.is_none()
                && !state.cookie_manager.confirm_clear_all
                && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                open = false;
            }
            egui::ScrollArea::vertical()
                .id_salt("cookie-session-content")
                .max_height((context.content_rect().height() - 140.0).clamp(80.0, 300.0))
                .auto_shrink([true, false])
                .show(ui, |ui| {
            let previous_tab = state.cookie_manager.show_script_domains;
            cookie_tabs(ui, &mut state.cookie_manager.show_script_domains);
            if previous_tab != state.cookie_manager.show_script_domains {
                state.cookie_manager.notice = None;
                state.cookie_manager.error = None;
            }
            ui.add_space(8.0);
            if !state.cookie_manager.show_script_domains {
            ui.label(
                "Cookies are kept in memory for this app session. Values are hidden by default.",
            );
            ui.horizontal_wrapped(|ui| {
                ui.label("Filter");
                text_edit(
                    ui,
                    egui::TextEdit::singleline(&mut state.cookie_manager.filter)
                        .hint_text("Name or domain")
                        .desired_width(260.0),
                    true,
                );
                ui.checkbox(&mut state.cookie_manager.reveal_values, "Reveal values");
            });
            ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            !state.cookie_manager.cookies.is_empty()
                                && state.cookie_manager.pending.is_none(),
                            egui::Button::new("Clear all"),
                        )
                        .clicked()
                    {
                        state.cookie_manager.confirm_clear_all = true;
                    }
                    if ui
                        .add_enabled(
                            state.cookie_manager.pending.is_none(),
                            egui::Button::new("Add cookie"),
                        )
                        .clicked()
                    {
                        state.cookie_manager.editor = Some(CookieDraft::new(
                            HttpCookie {
                                name: String::new(),
                                value: String::new(),
                                domain: String::new(),
                                host_only: true,
                                path: "/".into(),
                                expires: None,
                                max_age: None,
                                secure: false,
                                http_only: false,
                                same_site: None,
                            },
                            None,
                        ));
                    }
            });

            }
            if state.cookie_manager.show_script_domains {
            ui.label(RichText::new("Script access allowlist").strong());
            ui.label(
                "HTTP scripts can use pm.cookies.jar() only for these domains and their subdomains.",
            );
            ui.horizontal_wrapped(|ui| {
                text_edit(
                    ui,
                    egui::TextEdit::singleline(&mut state.cookie_manager.new_allowed_domain)
                        .hint_text("example.com")
                        .desired_width(260.0),
                    true,
                );
                if ui
                    .add_enabled(
                        !state.cookie_manager.new_allowed_domain.trim().is_empty()
                            && state.cookie_manager.pending.is_none(),
                        egui::Button::new("Allow domain"),
                    )
                    .clicked()
                {
                    action = Some(CookieAction::AllowDomain(
                        state.cookie_manager.new_allowed_domain.trim().to_owned(),
                    ));
                    state.cookie_manager.new_allowed_domain.clear();
                }
            });
            if state.cookie_manager.allowed_domains.is_empty() {
                ui.label(RichText::new("No script domains are allowlisted.").small().color(MUTED));
            } else {
                ui.horizontal_wrapped(|ui| {
                    for domain in &state.cookie_manager.allowed_domains {
                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(domain);
                                if ui
                                    .add_enabled(
                                        state.cookie_manager.pending.is_none(),
                                        egui::Button::new("Remove"),
                                    )
                                    .clicked()
                                {
                                    action = Some(CookieAction::DisallowDomain(domain.clone()));
                                }
                            });
                        });
                    }
                });
            }
            }

            if let Some(notice) = &state.cookie_manager.notice {
                ui.label(RichText::new(notice).small().color(MUTED));
            }
            if let Some(error) = &state.cookie_manager.error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            if state.cookie_manager.pending.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Updating cookie session…");
                });
            }
            if state.cookie_manager.show_script_domains {
                return;
            }

            let cookies =
                filtered_cookies(&state.cookie_manager.cookies, &state.cookie_manager.filter);
            if cookies.is_empty() {
                ui.add_space(12.0);
                ui.label(if state.cookie_manager.cookies.is_empty() {
                    "No cookies in this session yet."
                } else {
                    "No cookies match this filter."
                });
                return;
            }

            let groups = group_cookies_by_domain(cookies);
            let single_domain = groups.len() == 1;
            for (domain, cookies) in groups {
                let (mut group, header) = cookie_domain_header(ui, domain, cookies.len(), single_domain);
                group.show_body_indented(&header, ui, |ui| {
                        for cookie in cookies {
                            render_cookie_row(
                                ui,
                                cookie,
                                state.cookie_manager.reveal_values,
                                state.cookie_manager.pending.is_some(),
                                &mut action,
                                &mut state.cookie_manager.editor,
                            );
                        }
                    });
            }
                });
        });
    state.cookie_manager.open = open;
    if state.cookie_manager.editor.is_some() {
        state.cookie_manager.error = None;
    }
    if let Some(action) = action {
        state.run_cookie_action(action);
    }
}

fn cookie_tabs(ui: &mut egui::Ui, show_script_domains: &mut bool) {
    ui.horizontal(|ui| {
        for (label, show_domains) in [("Manage cookies", false), ("Script domains", true)] {
            if super::super::theme::section_tab(
                ui,
                label,
                *show_script_domains == show_domains,
                None,
            )
            .clicked()
            {
                *show_script_domains = show_domains;
            }
        }
    });
}

#[cfg(test)]
mod tab_tests {
    use super::*;

    #[test]
    fn domain_header_toggles_with_keyboard_and_keeps_its_state() {
        let context = egui::Context::default();
        let frame = |events, focus| {
            let mut open = false;
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let (group, header) = cookie_domain_header(ui, "example.com", 1, false);
                        if focus {
                            header.request_focus();
                        }
                        open = group.is_open();
                        group.store(ui.ctx());
                    },
                )
                .drop_without_applying_deltas();
            open
        };
        assert!(!frame(vec![], true));
        let enter = || egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let tap = || {
            let mut release = enter();
            if let egui::Event::Key { pressed, .. } = &mut release {
                *pressed = false;
            }
            vec![enter(), release]
        };
        assert!(frame(tap(), false));
        assert!(frame(vec![], false));
        assert!(!frame(tap(), false));
    }

    #[test]
    fn cookie_tabs_switch_without_changing_the_other_tab() {
        let context = egui::Context::default();
        let mut domains = false;
        let mut frame = |events| {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| cookie_tabs(ui, &mut domains),
                )
                .drop_without_applying_deltas();
            domains
        };
        frame(vec![]);
        for (pos, expected) in [
            (egui::pos2(155.0, 22.0), true),
            (egui::pos2(55.0, 22.0), false),
        ] {
            frame(vec![egui::Event::PointerMoved(pos)]);
            frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }]);
            assert_eq!(
                frame(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }]),
                expected
            );
        }
    }
}

fn render_cookie_subdialog(context: &egui::Context, state: &mut WorkbenchState) {
    let mut action = None;
    if state.cookie_manager.confirm_clear_all {
        egui::Modal::new(egui::Id::unique("clear-cookie-session"))
            .frame(super::workspace_dialogs::dialog_frame())
            .show(context, |ui| {
                ui.heading("Clear cookie session?");
                ui.add_space(8.0);
                ui.label("All in-memory cookies will be removed. This cannot be undone.");
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            state.cookie_manager.pending.is_none(),
                            egui::Button::new("Clear cookies"),
                        )
                        .clicked()
                    {
                        action = Some(CookieAction::ClearAll);
                        state.cookie_manager.confirm_clear_all = false;
                    }
                    if ui.button("Cancel").clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                    {
                        state.cookie_manager.confirm_clear_all = false;
                    }
                });
            });
    }

    if let Some(editor) = state.cookie_manager.editor.as_mut()
        && !render_cookie_editor(
            context,
            editor,
            state.cookie_manager.pending.is_some(),
            state.cookie_manager.error.as_deref(),
            &mut action,
        )
    {
        state.cookie_manager.editor = None;
    }

    if let Some(action) = action {
        state.run_cookie_action(action);
    }
}

fn cookie_domain_header(
    ui: &mut egui::Ui,
    domain: &str,
    count: usize,
    default_open: bool,
) -> (egui::collapsing_header::CollapsingState, egui::Response) {
    let id = ui.make_persistent_id(("cookie-domain", domain));
    let mut group = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        default_open,
    );
    let arrow = if group.is_open() { "▾" } else { "▸" };
    let title = format!(
        "{arrow}  {domain}  ·  {count} cookie{}",
        if count == 1 { "" } else { "s" }
    );
    let header = ui
        .push_id(id, |ui| {
            ui.add(egui::Button::new(title).frame_when_inactive(false))
        })
        .inner;
    if header.clicked() {
        header.request_focus();
        group.toggle(ui);
    }
    super::super::theme::focus_outline(ui, &header, header.rect, 4);
    (group, header)
}

fn group_cookies_by_domain(
    cookies: Vec<&HttpCookie>,
) -> std::collections::BTreeMap<&str, Vec<&HttpCookie>> {
    let mut groups = std::collections::BTreeMap::<&str, Vec<&HttpCookie>>::new();
    for cookie in cookies {
        groups.entry(&cookie.domain).or_default().push(cookie);
    }
    groups
}

fn cookie_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    let response = ui.add_enabled(enabled, egui::Button::new(label));
    super::super::theme::focus_outline(ui, &response, response.rect, 4);
    response
}

fn render_cookie_row(
    ui: &mut egui::Ui,
    cookie: &HttpCookie,
    reveal_values: bool,
    pending: bool,
    action: &mut Option<CookieAction>,
    editor: &mut Option<CookieDraft>,
) {
    let domain = if cookie.host_only {
        cookie.domain.clone()
    } else {
        format!(".{}", cookie.domain)
    };
    let expires = cookie
        .expires
        .as_deref()
        .map(str::to_owned)
        .unwrap_or_else(|| {
            cookie
                .max_age
                .as_deref()
                .map(|max_age| format!("Max-Age={max_age}s"))
                .unwrap_or_else(|| "Session".into())
        });
    let flags = cookie_flags(cookie);
    ui.group(|ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&cookie.name).strong());
            ui.monospace(cookie_value(&cookie.value, reveal_values));
        });
        ui.label(
            RichText::new(format!("{domain}  ·  {}  ·  {expires}", cookie.path))
                .small()
                .color(MUTED),
        );
        if !flags.is_empty() {
            ui.label(RichText::new(flags.join(" · ")).small().color(MUTED));
        }
        ui.horizontal_wrapped(|ui| {
            if cookie_button(ui, "Edit", !pending).clicked() {
                *editor = Some(CookieDraft::new(
                    cookie.clone(),
                    Some((
                        cookie.name.clone(),
                        cookie.domain.clone(),
                        cookie.path.clone(),
                    )),
                ));
            }
            if cookie_button(ui, "Remove", !pending).clicked() {
                *action = Some(CookieAction::Remove {
                    name: cookie.name.clone(),
                    domain: cookie.domain.clone(),
                    path: cookie.path.clone(),
                });
            }
            if cookie_button(ui, "Clear domain", !pending).clicked() {
                *action = Some(CookieAction::ClearDomain(cookie.domain.clone()));
            }
        });
    });
}

fn render_cookie_editor(
    context: &egui::Context,
    editor: &mut CookieDraft,
    pending: bool,
    error: Option<&str>,
    action: &mut Option<CookieAction>,
) -> bool {
    let editing = editor.original.is_some();
    let mut open = true;
    egui::Modal::new(egui::Id::unique("cookie-editor"))
        .frame(super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(200.0, 480.0));
            ui.heading(if editing { "Edit cookie" } else { "Add cookie" });
            if let Some(error) = error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            ui.add_space(12.0);
            egui::ScrollArea::vertical()
                .id_salt("cookie-editor-fields-scroll")
                .max_height((context.content_rect().height() - 160.0).clamp(80.0, 480.0))
                .show(ui, |ui| {
                    render_cookie_fields(ui, editor, pending);
                });
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!pending, egui::Button::new("Save cookie"))
                    .clicked()
                {
                    *action = Some(CookieAction::Save {
                        original: editor.original.clone(),
                        cookie: editor.clone().into_cookie(),
                    });
                }
                if !pending
                    && (ui.button("Cancel").clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape)))
                {
                    open = false;
                }
            });
        });
    if !open {
        *action = None;
    }
    open
}

fn cookie_field(ui: &mut egui::Ui, label: &str, content: impl FnOnce(&mut egui::Ui)) {
    if ui.available_width() >= 400.0 {
        ui.horizontal(|ui| {
            ui.allocate_ui(egui::vec2(130.0, 0.0), |ui| {
                ui.set_min_width(130.0);
                ui.label(label);
            });
            content(ui);
        });
    } else {
        ui.label(label);
        content(ui);
    }
    ui.add_space(4.0);
}

fn render_cookie_fields(ui: &mut egui::Ui, editor: &mut CookieDraft, pending: bool) {
    if pending {
        ui.memory_mut(|memory| memory.stop_text_input());
    }
    ui.add_enabled_ui(!pending, |ui| {
        cookie_field(ui, "Name", |ui| {
            let width = ui.available_width().min(300.0);
            let response = text_edit(
                ui,
                egui::TextEdit::singleline(&mut editor.cookie.name).desired_width(width),
                true,
            );
            if !pending && std::mem::take(&mut editor.focus_name) {
                response.request_focus();
            }
        });
        cookie_field(ui, "Value", |ui| {
            ui.horizontal_wrapped(|ui| {
                let width = (ui.available_width() - 70.0).clamp(60.0, 220.0);
                text_edit(
                    ui,
                    egui::TextEdit::singleline(&mut editor.cookie.value)
                        .password(!editor.reveal_value)
                        .desired_width(width),
                    true,
                );
                ui.checkbox(&mut editor.reveal_value, "Reveal");
            });
        });
        for (label, value, hint) in [
            ("Domain", &mut editor.cookie.domain, ""),
            ("Path", &mut editor.cookie.path, ""),
            ("Max-Age (seconds)", &mut editor.max_age, ""),
            ("Expires (HTTP date)", &mut editor.expires, ""),
            ("SameSite", &mut editor.same_site, "Strict, Lax, or None"),
        ] {
            cookie_field(ui, label, |ui| {
                let width = ui.available_width().min(300.0);
                text_edit(
                    ui,
                    egui::TextEdit::singleline(value)
                        .hint_text(hint)
                        .desired_width(width),
                    true,
                );
            });
        }
        cookie_field(ui, "Scope", |ui| {
            ui.checkbox(&mut editor.cookie.host_only, "Host only");
        });
        cookie_field(ui, "Flags", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut editor.cookie.secure, "Secure");
                ui.checkbox(&mut editor.cookie.http_only, "HttpOnly");
            });
        });
    });
}

fn cookie_flags(cookie: &HttpCookie) -> Vec<String> {
    let mut flags = Vec::new();
    if cookie.secure {
        flags.push("Secure".into());
    }
    if cookie.http_only {
        flags.push("HttpOnly".into());
    }
    if let Some(same_site) = &cookie.same_site {
        flags.push(format!("SameSite={same_site}"));
    }
    flags
}

#[cfg(test)]
mod tests {
    use super::{
        CookieDraft, HttpCookie, WorkbenchState, group_cookies_by_domain, render,
        render_cookie_fields,
    };
    use eframe::egui;
    use pocketfox_core::Application;

    fn draft() -> CookieDraft {
        CookieDraft::new(
            HttpCookie {
                name: String::new(),
                value: String::new(),
                domain: String::new(),
                host_only: true,
                path: "/".into(),
                expires: None,
                max_age: None,
                secure: false,
                http_only: false,
                same_site: None,
            },
            None,
        )
    }

    #[test]
    fn cookies_are_grouped_by_domain_without_losing_entries() {
        let mut cookies = [draft().cookie, draft().cookie, draft().cookie];
        cookies[0].domain = "b.example".into();
        cookies[1].domain = "a.example".into();
        cookies[2].domain = "b.example".into();
        let groups = group_cookies_by_domain(cookies.iter().collect());
        assert_eq!(
            groups.keys().copied().collect::<Vec<_>>(),
            ["a.example", "b.example"]
        );
        assert_eq!(groups["b.example"].len(), 2);
    }

    #[test]
    fn cookie_form_fits_narrow_and_wide_windows_and_focuses_name() {
        for width in [320.0, 640.0] {
            let context = egui::Context::default();
            let mut editor = draft();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 700.0));
            for events in [vec![], vec![egui::Event::Text("session".into())]] {
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default()
                            .show(ui, |ui| render_cookie_fields(ui, &mut editor, false));
                    },
                );
                let outside = output
                    .shapes
                    .iter()
                    .filter_map(|shape| {
                        if let egui::Shape::Text(text) = &shape.shape
                            && !text.galley.text().is_empty()
                            && !screen.contains_rect(text.visual_bounding_rect())
                        {
                            Some(text.galley.text().to_owned())
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>();
                output.drop_without_applying_deltas();
                assert!(outside.is_empty(), "width {width}: {outside:?}");
            }
            assert_eq!(editor.cookie.name, "session");
        }
    }

    #[test]
    fn pending_cookie_form_does_not_accept_typing() {
        let context = egui::Context::default();
        let mut editor = draft();
        for events in [vec![], vec![egui::Event::Text("ignored".into())]] {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        render_cookie_fields(ui, &mut editor, true);
                    },
                )
                .drop_without_applying_deltas();
        }
        assert!(editor.cookie.name.is_empty());
    }

    #[test]
    fn pending_cookie_form_releases_existing_focus() {
        let context = egui::Context::default();
        let mut editor = draft();
        context
            .run_ui(egui::RawInput::default(), |ui| {
                render_cookie_fields(ui, &mut editor, false);
            })
            .drop_without_applying_deltas();
        context
            .run_ui(
                egui::RawInput {
                    events: vec![egui::Event::Text("ignored".into())],
                    ..Default::default()
                },
                |ui| {
                    render_cookie_fields(ui, &mut editor, true);
                },
            )
            .drop_without_applying_deltas();
        assert!(editor.cookie.name.is_empty());
    }

    #[test]
    fn tab_moves_from_name_to_cookie_value() {
        let context = egui::Context::default();
        let mut editor = draft();
        for events in [
            vec![],
            vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![egui::Event::Text("value".into())],
        ] {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        render_cookie_fields(ui, &mut editor, false);
                    },
                )
                .drop_without_applying_deltas();
        }
        assert_eq!(editor.cookie.name, "");
        assert_eq!(editor.cookie.value, "value");
    }

    #[test]
    fn cookie_subdialogs_receive_input_without_parent_modal() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.cookie_manager.open = true;
        state.cookie_manager.confirm_clear_all = true;
        let mut cancel = None;
        for _ in 0..4 {
            let output =
                context.run_ui(egui::RawInput::default(), |ui| render(ui.ctx(), &mut state));
            cancel = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Cancel" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            });
            output.drop_without_applying_deltas();
        }
        let pos = cancel.expect("cancel confirmation");
        for pressed in [true, false] {
            context
                .run_ui(
                    egui::RawInput {
                        events: vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |ui| render(ui.ctx(), &mut state),
                )
                .drop_without_applying_deltas();
        }
        assert!(state.cookie_manager.open);
        assert!(!state.cookie_manager.confirm_clear_all);
        state.cookie_manager.editor = Some(draft());
        for events in [vec![], vec![egui::Event::Text("session".into())]] {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| render(ui.ctx(), &mut state),
                )
                .drop_without_applying_deltas();
        }
        assert_eq!(
            state.cookie_manager.editor.as_ref().unwrap().cookie.name,
            "session"
        );
    }
}
