//! # release.rs — this copy's version against the latest GitHub release
//!
//! Same check as Callsign's: one GET of the repo's latest public release on
//! a worker thread at startup (and from Settings › Version › Check again),
//! compared with `CARGO_PKG_VERSION`. The rail shows a line when GitHub has
//! a newer release; Settings shows the result and links to the release page.
//! Nothing is downloaded or replaced. Tests never reach the network
//! (`check_release` returns at once under `cfg(test)`).
//!
//! The version comes from `Cargo.toml`, so bump `version` there before
//! tagging; the tag (`v1.0-Beta`, `v1.1`, …) is compared by its numbers, and
//! anything after `-` or `+` is ignored.

use std::cmp::Ordering;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const LATEST_URL: &str = "https://api.github.com/repos/eszyman/il2missionutility/releases/latest";

/// Where the releases are listed, for when the check failed.
pub const RELEASES_PAGE: &str = "https://github.com/eszyman/il2missionutility/releases";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishedRelease {
    pub tag: String,
    pub page: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VersionOrder {
    Same,
    Behind,
    Ahead,
}

#[derive(Clone, Debug)]
pub enum ReleaseLook {
    /// Not asked yet (tests, or before the first frame).
    NotChecked,
    Checking,
    Ready {
        published: PublishedRelease,
        order: VersionOrder,
    },
    Failed(String),
}

/// The check's result, shared with its worker thread.
#[derive(Clone)]
pub struct ReleaseCheck {
    look: Arc<Mutex<ReleaseLook>>,
    busy: Arc<AtomicBool>,
}

impl Default for ReleaseCheck {
    fn default() -> Self {
        Self {
            look: Arc::new(Mutex::new(ReleaseLook::NotChecked)),
            busy: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl ReleaseCheck {
    pub fn look(&self) -> ReleaseLook {
        self.look
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn busy(&self) -> bool {
        self.busy.load(AtomicOrdering::SeqCst)
    }

    /// The newer release's tag, when GitHub has one.
    pub fn newer(&self) -> Option<PublishedRelease> {
        match self.look() {
            ReleaseLook::Ready {
                published,
                order: VersionOrder::Behind,
            } => Some(published),
            _ => None,
        }
    }

    /// Ask GitHub on a worker; `ctx` repaints when the answer is in. A check
    /// already under way is left to finish. Does nothing in tests.
    pub fn start(&self, ctx: &eframe::egui::Context) {
        if cfg!(test) {
            return;
        }
        if self
            .busy
            .compare_exchange(false, true, AtomicOrdering::SeqCst, AtomicOrdering::SeqCst)
            .is_err()
        {
            return;
        }
        self.set(ReleaseLook::Checking);
        let me = self.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let next = match fetch_latest_release() {
                Ok(published) => match compare_versions(VERSION, &published.tag) {
                    Ok(order) => ReleaseLook::Ready { published, order },
                    Err(err) => ReleaseLook::Failed(err),
                },
                Err(err) => ReleaseLook::Failed(err),
            };
            me.set(next);
            me.busy.store(false, AtomicOrdering::SeqCst);
            ctx.request_repaint();
        });
    }

    #[cfg(test)]
    pub fn set_for_test(&self, look: ReleaseLook) {
        self.set(look);
    }

    fn set(&self, look: ReleaseLook) {
        *self
            .look
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = look;
    }
}

pub fn fetch_latest_release() -> Result<PublishedRelease, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent(format!("IL2MissionUtility/{VERSION}"))
        .build()
        .map_err(|err| err.to_string())?;
    let response = client
        .get(LATEST_URL)
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|err| format!("Couldn't reach GitHub. {err}"))?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err("GitHub has no published release yet.".into());
    }
    if !status.is_success() {
        return Err(format!("GitHub answered {status}."));
    }
    let text = response
        .text()
        .map_err(|err| format!("GitHub's answer was cut off. {err}"))?;
    read_release(&text)
}

/// The tag and page of a `releases/latest` answer.
fn read_release(text: &str) -> Result<PublishedRelease, String> {
    let body: serde_json::Value = serde_json::from_str(text)
        .map_err(|err| format!("GitHub's answer wasn't a release. {err}"))?;
    let field = |name: &str| {
        body.get(name)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let tag = field("tag_name");
    if tag.is_empty() {
        return Err("GitHub's latest release has no version.".into());
    }
    Ok(PublishedRelease {
        tag,
        page: field("html_url"),
    })
}

pub fn compare_versions(current: &str, latest_tag: &str) -> Result<VersionOrder, String> {
    let current_parts = parse_version(current)
        .ok_or_else(|| format!("This copy's version '{current}' is not a number."))?;
    let latest_parts = parse_version(latest_tag)
        .ok_or_else(|| format!("GitHub's version '{latest_tag}' is not a number."))?;
    Ok(match current_parts.cmp(&latest_parts) {
        Ordering::Equal => VersionOrder::Same,
        Ordering::Less => VersionOrder::Behind,
        Ordering::Greater => VersionOrder::Ahead,
    })
}

fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let text = text.trim().trim_start_matches(['v', 'V']);
    let text = text.split(['-', '+']).next()?.trim();
    if text.is_empty() {
        return None;
    }
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_line_up_with_or_without_a_v() {
        assert_eq!(compare_versions("0.3.0", "v0.3.0").unwrap(), VersionOrder::Same);
        assert_eq!(compare_versions("0.2.0", "v0.3.0").unwrap(), VersionOrder::Behind);
        assert_eq!(compare_versions("0.3.0", "v0.2.0").unwrap(), VersionOrder::Ahead);
        assert_eq!(compare_versions("1.0.0", "v0.9.9").unwrap(), VersionOrder::Ahead);
    }

    #[test]
    fn this_projects_tags_compare_by_their_numbers() {
        // The tags this repo uses: `v0.7-Alpha`, `v1.0-Beta`, …
        assert_eq!(compare_versions("1.0.0", "v1.0-Beta").unwrap(), VersionOrder::Same);
        assert_eq!(compare_versions("1.0.0", "v0.7-Alpha").unwrap(), VersionOrder::Ahead);
        assert_eq!(compare_versions("1.0.0", "v1.1-Beta").unwrap(), VersionOrder::Behind);
        assert_eq!(compare_versions("1.0.0", "V1.0.1").unwrap(), VersionOrder::Behind);
        assert!(compare_versions("1.0.0", "beta").is_err());
        assert!(compare_versions("1.0.0", "v1.2.3.4").is_err());
    }

    #[test]
    fn a_latest_release_answer_gives_its_tag_and_page() {
        let text = r#"{"tag_name":"v1.0-Beta","html_url":"https://github.com/eszyman/il2missionutility/releases/tag/v1.0-Beta","name":"Version 1.0 Beta"}"#;
        let release = read_release(text).unwrap();
        assert_eq!(release.tag, "v1.0-Beta");
        assert!(release.page.ends_with("/releases/tag/v1.0-Beta"));
        assert!(read_release(r#"{"tag_name":"  "}"#).is_err());
        assert!(read_release("<html>").is_err());
    }

    #[test]
    fn the_check_never_runs_in_tests() {
        let check = ReleaseCheck::default();
        check.start(&eframe::egui::Context::default());
        assert!(matches!(check.look(), ReleaseLook::NotChecked));
        assert!(!check.busy());
        check.set_for_test(ReleaseLook::Ready {
            published: PublishedRelease {
                tag: "v1.1".into(),
                page: String::new(),
            },
            order: VersionOrder::Behind,
        });
        assert_eq!(check.newer().unwrap().tag, "v1.1");
    }
}
