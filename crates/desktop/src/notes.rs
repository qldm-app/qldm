//! Decides what the user is told.

use qldm_language::{n, t};
use std::collections::HashMap;

use qldm_ipc::plan::Then;
use qldm_ipc::{Changes, Download, Release, State};

use crate::prefs::Prefs;

#[derive(Debug, PartialEq)]
pub struct Note {
    pub title: String,
    pub text: String,
    pub ids: Vec<i64>,
    pub about: About,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    Finished,
    Update,
    Other,
}

impl Note {
    pub fn one(&self) -> Option<i64> {
        match self.ids[..] {
            [id] => Some(id),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Watcher {
    known: Option<HashMap<i64, State>>,
}

pub fn name(d: &Download) -> String {
    let from_url = || {
        let path = d.url.split(['?', '#']).next().unwrap_or_default();
        path.rsplit('/').find(|p| !p.is_empty()).unwrap_or(&d.url).to_string()
    };
    let file = d.file.as_ref().and_then(|f| f.file_name());
    file.map_or_else(from_url, |n| n.to_string_lossy().into_owned())
}

impl Watcher {
    pub fn notes(&mut self, changes: &Changes, prefs: &Prefs, looking: bool) -> Vec<Note> {
        let first = self.known.is_none();
        let known = self.known.get_or_insert_default();
        if changes.all {
            known.retain(|id, _| changes.items.iter().any(|d| d.id == *id));
        }
        let (mut finished, mut failed, mut started) = (Vec::new(), Vec::new(), Vec::new());
        for d in &changes.items {
            let before = known.insert(d.id, d.state);
            if first || before == Some(d.state) {
                continue;
            }
            match d.state {
                State::Done if prefs.notify_finished => finished.push(d),
                State::Failed if prefs.notify_failed => failed.push(d),
                State::Queued | State::Running if before.is_none() && !d.asks && prefs.notify_started => {
                    started.push(d)
                }
                _ => {}
            }
        }
        for id in &changes.removed {
            known.remove(id);
        }
        if looking {
            return Vec::new();
        }
        let note = |list: Vec<&Download>, one: &str, many: fn(usize) -> String, about: About| match list[..] {
            [] => None,
            [d] => Some(Note {
                title: one.into(),
                text: match (&d.error, d.state) {
                    (Some(e), State::Failed) => format!("{}\n{e}", name(d)),
                    (_, State::Done) if is_page(d) => {
                        t!("{}\nThe server sent a web page instead of the file.", name(d))
                    }
                    _ => name(d),
                },
                ids: vec![d.id],
                about,
            }),
            _ => Some(Note {
                title: many(list.len()),
                text: list.iter().take(3).map(|d| name(d)).collect::<Vec<_>>().join("\n"),
                ids: list.iter().map(|d| d.id).collect(),
                about,
            }),
        };
        [
            note(
                finished,
                t!("Download completed"),
                |n| n!(n, "1 download completed", "{n} downloads completed"),
                About::Finished,
            ),
            note(
                failed,
                t!("Download failed"),
                |n| n!(n, "1 download failed", "{n} downloads failed"),
                About::Other,
            ),
            note(
                started,
                t!("Download started"),
                |n| n!(n, "1 download started", "{n} downloads started"),
                About::Other,
            ),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Completed downloads that are to be opened. Call it before `notes`.
    pub fn to_open(&self, changes: &Changes) -> Vec<i64> {
        let Some(known) = &self.known else { return Vec::new() };
        let ends = |d: &&Download| {
            d.state == State::Done && d.then == Then::Open && known.get(&d.id).is_some_and(|s| *s != State::Done)
        };
        changes.items.iter().filter(ends).map(|d| d.id).collect()
    }

    pub fn release(release: &Release, prefs: &Prefs) -> Option<Note> {
        let newer = release.newer.as_ref()?;
        let known = release.step.is_some() || prefs.told_version.as_ref() == Some(&newer.version);
        (!known).then(|| Note {
            title: t!("QLDM {} is available", newer.version),
            text: newer.notes.lines().find(|l| !l.is_empty()).unwrap_or_default().into(),
            ids: Vec::new(),
            about: if release.can_install {
                About::Update
            } else {
                About::Other
            },
        })
    }

    pub fn busy(&self) -> (usize, usize) {
        let count = |s| self.known.iter().flatten().filter(|(_, state)| **state == s).count();
        (count(State::Running), count(State::Queued))
    }
}

fn is_page(d: &Download) -> bool {
    let html = d
        .content_type
        .as_deref()
        .is_some_and(|t| t.trim_start().to_ascii_lowercase().starts_with("text/html"));
    let name = name(d).to_lowercase();
    let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
    html && !["", "htm", "html", "xhtml", "php", "asp", "aspx", "jsp"].contains(&extension)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn changes(all: bool, items: &[(i64, &str)], removed: &[i64]) -> Changes {
        let item = |(id, state): &(i64, &str)| {
            json!({"id": id, "url": format!("https://a/files/{id}.zip?x=1"), "dir": "", "state": state, "done": 0, "speed": 0,
                "connections": 0, "priority": 0, "rate_limit": 0, "added_at": 0, "error": (*state == "failed").then_some("gone")})
        };
        let items: Vec<_> = items.iter().map(item).collect();
        serde_json::from_value(
            json!({"revision": 1, "all": all, "more": false, "items": items, "removed": removed, "stopping": false}),
        )
        .unwrap()
    }

    #[test]
    fn only_what_happens_is_told() {
        let (mut w, p) = (Watcher::default(), Prefs::default());
        let titles = |w: &mut Watcher, c: &Changes| -> Vec<String> {
            w.notes(c, &p, false)
                .into_iter()
                .map(|n| format!("{}: {}", n.title, n.text))
                .collect()
        };
        assert!(titles(&mut w, &changes(true, &[(1, "done"), (2, "running")], &[])).is_empty());
        assert_eq!(w.busy(), (1, 0));
        assert_eq!(
            titles(&mut w, &changes(false, &[(2, "done")], &[])),
            ["Download completed: 2.zip"]
        );
        assert_eq!(
            titles(&mut w, &changes(false, &[(3, "queued")], &[1])),
            ["Download started: 3.zip"]
        );
        assert!(titles(&mut w, &changes(false, &[(3, "running")], &[])).is_empty());
        assert_eq!(
            titles(&mut w, &changes(false, &[(3, "failed")], &[])),
            ["Download failed: 3.zip\ngone"]
        );
        assert_eq!(
            titles(
                &mut w,
                &changes(true, &[(2, "done"), (3, "failed"), (4, "done"), (5, "done")], &[])
            ),
            ["2 downloads completed: 4.zip\n5.zip"]
        );
        assert!(
            w.notes(&changes(false, &[(6, "queued")], &[]), &p, true).is_empty(),
            "the user is looking"
        );
        let quiet = Prefs {
            notify_failed: false,
            ..Default::default()
        };
        assert!(
            w.notes(&changes(false, &[(6, "failed")], &[]), &quiet, false)
                .is_empty()
        );
    }

    #[test]
    fn a_completed_download_is_opened_once() {
        let mut w = Watcher::default();
        let with = |state: &str| {
            let mut c = changes(false, &[(1, state), (2, state)], &[]);
            c.items[0].then = Then::Open;
            c
        };
        assert!(w.to_open(&with("done")).is_empty(), "completed before the start");
        w.notes(&with("running"), &Prefs::default(), false);
        assert!(w.to_open(&with("running")).is_empty());
        assert_eq!(w.to_open(&with("done")), [1]);
        w.notes(&with("done"), &Prefs::default(), false);
        assert!(w.to_open(&with("done")).is_empty());
    }

    #[test]
    fn a_newer_version_is_told_once() {
        let newer = qldm_ipc::Newer {
            version: "0.6.0".into(),
            notes: "\nSchedules.\nMore".into(),
            ..Default::default()
        };
        let mut release = Release {
            can_install: true,
            ..Default::default()
        };
        let mut prefs = Prefs::default();
        assert!(Watcher::release(&release, &prefs).is_none());
        release.newer = Some(newer);
        let note = Watcher::release(&release, &prefs).unwrap();
        assert_eq!(
            (note.title.as_str(), note.text.as_str()),
            ("QLDM 0.6.0 is available", "Schedules.")
        );
        assert_eq!(note.about, About::Update);
        prefs.told_version = Some("0.6.0".into());
        assert!(Watcher::release(&release, &prefs).is_none());
    }
}
