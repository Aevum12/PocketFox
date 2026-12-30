use super::WorkbenchState;
use eframe::egui;
use pocketfox_core::{Application, HttpCookie};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(in crate::ui) struct CookieManagerState {
    pub(in crate::ui) open: bool,
    pub(in crate::ui) show_script_domains: bool,
    pub(in crate::ui) filter: String,
    pub(in crate::ui) reveal_values: bool,
    pub(in crate::ui) confirm_clear_all: bool,
    pub(in crate::ui) editor: Option<CookieDraft>,
    pub(in crate::ui) cookies: Vec<HttpCookie>,
    pub(in crate::ui) allowed_domains: Vec<String>,
    pub(in crate::ui) new_allowed_domain: String,
    pub(in crate::ui) pending: Option<Receiver<Result<CookieTaskOutput, String>>>,
    pub(in crate::ui) error: Option<String>,
    pub(in crate::ui) notice: Option<String>,
    refresh_after: Option<std::time::Instant>,
}

#[derive(Clone)]
pub(in crate::ui) struct CookieDraft {
    pub(in crate::ui) cookie: HttpCookie,
    pub(in crate::ui) original: Option<(String, String, String)>,
    pub(in crate::ui) expires: String,
    pub(in crate::ui) max_age: String,
    pub(in crate::ui) same_site: String,
    pub(in crate::ui) reveal_value: bool,
    pub(in crate::ui) focus_name: bool,
}

impl CookieDraft {
    pub(in crate::ui) fn new(
        cookie: HttpCookie,
        original: Option<(String, String, String)>,
    ) -> Self {
        Self {
            expires: cookie.expires.clone().unwrap_or_default(),
            max_age: cookie.max_age.clone().unwrap_or_default(),
            same_site: cookie.same_site.clone().unwrap_or_default(),
            cookie,
            original,
            reveal_value: false,
            focus_name: true,
        }
    }

    pub(in crate::ui) fn into_cookie(mut self) -> HttpCookie {
        self.cookie.expires = nonempty(self.expires);
        self.cookie.max_age = nonempty(self.max_age);
        self.cookie.same_site = nonempty(self.same_site);
        self.cookie
    }
}

fn nonempty(value: String) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.trim().to_owned())
}

pub(in crate::ui) struct CookieTaskOutput {
    cookies: Vec<HttpCookie>,
    allowed_domains: Vec<String>,
    notice: Option<String>,
}

enum CookieTask {
    Refresh,
    Save {
        original: Option<(String, String, String)>,
        cookie: HttpCookie,
    },
    Remove {
        name: String,
        domain: String,
        path: String,
    },
    ClearDomain(String),
    ClearAll,
    AllowDomain(String),
    DisallowDomain(String),
}

impl WorkbenchState {
    pub(in crate::ui) fn open_cookie_manager(&mut self) {
        self.cookie_manager.open = true;
        self.cookie_manager.show_script_domains = false;
        self.cookie_manager.error = None;
        self.start_cookie_task(CookieTask::Refresh);
    }

    fn start_cookie_task(&mut self, task: CookieTask) {
        let Some(application) = self
            .documents
            .first()
            .map(|document| document.application.clone())
        else {
            self.cookie_manager.error = Some("Core application is unavailable".into());
            return;
        };
        let (sender, receiver) = mpsc::channel();
        self.cookie_manager.pending = Some(receiver);
        self.cookie_manager.refresh_after = None;
        std::thread::spawn(move || {
            let result = run_cookie_task((*application).clone(), task);
            let _ = sender.send(result);
        });
    }

    pub(in crate::ui) fn poll_cookie_task(&mut self, context: &egui::Context) {
        let result = match self.cookie_manager.pending.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => {
                    context.request_repaint_after(std::time::Duration::from_millis(40));
                    None
                }
                Err(TryRecvError::Disconnected) => Some(Err(
                    "Cookie operation stopped before returning results".into(),
                )),
            },
            None => None,
        };
        if let Some(result) = result {
            self.cookie_manager.pending = None;
            match result {
                Ok(output) => {
                    self.cookie_manager.cookies = output.cookies;
                    self.cookie_manager.allowed_domains = output.allowed_domains;
                    if output.notice.as_deref().is_some_and(|notice| {
                        notice.starts_with("Added ") || notice.starts_with("Updated ")
                    }) {
                        self.cookie_manager.editor = None;
                    }
                    if output.notice.is_some() {
                        self.cookie_manager.notice = output.notice;
                    }
                    self.cookie_manager.error = None;
                    self.cookie_manager.refresh_after =
                        Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
                }
                Err(error) => self.cookie_manager.error = Some(error),
            }
        }
        if self.cookie_manager.open
            && self.cookie_manager.pending.is_none()
            && let Some(refresh_after) = self.cookie_manager.refresh_after
        {
            let delay = refresh_after.saturating_duration_since(std::time::Instant::now());
            if delay.is_zero() {
                self.start_cookie_task(CookieTask::Refresh);
            } else {
                context.request_repaint_after(delay);
            }
        }
    }

    pub(in crate::ui) fn run_cookie_action(&mut self, action: CookieAction) {
        self.start_cookie_task(action.into());
    }
}

fn run_cookie_task(application: Application, task: CookieTask) -> Result<CookieTaskOutput, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("could not start cookie operation: {error}"))?;
    runtime.block_on(async move {
        let notice = match task {
            CookieTask::Refresh => None,
            CookieTask::Save { original, cookie } => {
                if let Some((name, domain, path)) = original {
                    application
                        .replace_session_cookie(&name, &domain, &path, cookie.clone())
                        .await?;
                    Some(format!(
                        "Updated {} on {}{}",
                        cookie.name, cookie.domain, cookie.path
                    ))
                } else {
                    application.set_session_cookie(cookie.clone()).await?;
                    Some(format!(
                        "Added {} on {}{}",
                        cookie.name, cookie.domain, cookie.path
                    ))
                }
            }
            CookieTask::Remove { name, domain, path } => {
                if application
                    .remove_session_cookie(&name, &domain, &path)
                    .await
                {
                    Some(format!("Removed {name} from {domain}{path}"))
                } else {
                    Some("Cookie was already removed".into())
                }
            }
            CookieTask::ClearDomain(domain) => {
                let count = application.clear_session_cookie_domain(&domain).await;
                Some(format!("Removed {count} cookies from {domain}"))
            }
            CookieTask::ClearAll => {
                application.clear_session_cookies().await;
                Some("Cookie session cleared".into())
            }
            CookieTask::AllowDomain(domain) => {
                let added = application.allow_cookie_script_domain(&domain).await?;
                Some(if added {
                    format!("Allowed scripts to access {domain}")
                } else {
                    format!("{domain} is already allowlisted")
                })
            }
            CookieTask::DisallowDomain(domain) => {
                let removed = application.disallow_cookie_script_domain(&domain).await?;
                Some(if removed {
                    format!("Removed {domain} from the script cookie allowlist")
                } else {
                    format!("{domain} was not allowlisted")
                })
            }
        };
        Ok(CookieTaskOutput {
            cookies: application.session_cookies().await,
            allowed_domains: application.cookie_script_domain_allowlist().await,
            notice,
        })
    })
}

pub(in crate::ui) enum CookieAction {
    Save {
        original: Option<(String, String, String)>,
        cookie: HttpCookie,
    },
    Remove {
        name: String,
        domain: String,
        path: String,
    },
    ClearDomain(String),
    ClearAll,
    AllowDomain(String),
    DisallowDomain(String),
}

impl From<CookieAction> for CookieTask {
    fn from(action: CookieAction) -> Self {
        match action {
            CookieAction::Save { original, cookie } => Self::Save { original, cookie },
            CookieAction::Remove { name, domain, path } => Self::Remove { name, domain, path },
            CookieAction::ClearDomain(domain) => Self::ClearDomain(domain),
            CookieAction::ClearAll => Self::ClearAll,
            CookieAction::AllowDomain(domain) => Self::AllowDomain(domain),
            CookieAction::DisallowDomain(domain) => Self::DisallowDomain(domain),
        }
    }
}

pub(in crate::ui) fn filtered_cookies<'a>(
    cookies: &'a [HttpCookie],
    filter: &str,
) -> Vec<&'a HttpCookie> {
    let filter = filter.trim().to_ascii_lowercase();
    let mut matches = cookies
        .iter()
        .filter(|cookie| {
            filter.is_empty()
                || cookie.name.to_ascii_lowercase().contains(&filter)
                || cookie.domain.to_ascii_lowercase().contains(&filter)
        })
        .collect::<Vec<_>>();
    matches.sort_by(|left, right| {
        left.domain
            .cmp(&right.domain)
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.path.cmp(&right.path))
    });
    matches
}

pub(in crate::ui) fn cookie_value(value: &str, reveal: bool) -> &str {
    if reveal { value } else { "••••••" }
}

#[cfg(test)]
mod tests {
    use super::{cookie_value, filtered_cookies};
    use pocketfox_core::HttpCookie;

    fn cookie(name: &str, domain: &str) -> HttpCookie {
        HttpCookie {
            name: name.into(),
            value: "secret".into(),
            domain: domain.into(),
            host_only: true,
            path: "/".into(),
            expires: None,
            max_age: None,
            secure: true,
            http_only: true,
            same_site: None,
        }
    }

    #[test]
    fn cookie_filter_matches_name_or_domain_case_insensitively() {
        let cookies = [
            cookie("theme", "web.test"),
            cookie("SessionId", "api.example.test"),
        ];
        assert_eq!(filtered_cookies(&cookies, "SESSION").len(), 1);
        assert_eq!(filtered_cookies(&cookies, "EXAMPLE.TEST").len(), 1);
        assert_eq!(filtered_cookies(&cookies, "")[0].name, "SessionId");
        assert_eq!(filtered_cookies(&cookies, "missing").len(), 0);
    }

    #[test]
    fn cookie_values_are_hidden_until_revealed() {
        assert_eq!(cookie_value("secret", false), "••••••");
        assert_eq!(cookie_value("secret", true), "secret");
    }
}
