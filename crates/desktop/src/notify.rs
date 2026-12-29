//! Windows notifications.

use std::collections::{HashMap, VecDeque};

use qldm_ipc::{Changes, Download, Release, State};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastActivatedEventArgs, ToastNotification, ToastNotificationManager};
use windows::core::{HSTRING, Interface};

use crate::prefs::Prefs;
use crate::shell::APP_ID;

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

fn group() -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    qldm_ipc::data_dir().unwrap_or_default().hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

impl Note {
    fn one(&self) -> Option<i64> {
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
        let note = |list: Vec<&Download>, one: &str, many: &str, about: About| match list[..] {
            [] => None,
            [d] => Some(Note {
                title: one.into(),
                text: match (&d.error, d.state) {
                    (Some(e), State::Failed) => format!("{}\n{e}", name(d)),
                    (_, State::Done) if is_page(d) => {
                        format!("{}\nThe server sent a web page instead of the file.", name(d))
                    }
                    _ => name(d),
                },
                ids: vec![d.id],
                about,
            }),
            _ => Some(Note {
                title: format!("{} {many}", list.len()),
                text: list.iter().take(3).map(|d| name(d)).collect::<Vec<_>>().join("\n"),
                ids: list.iter().map(|d| d.id).collect(),
                about,
            }),
        };
        [
            note(finished, "Download completed", "downloads completed", About::Finished),
            note(failed, "Download failed", "downloads failed", About::Other),
            note(started, "Download started", "downloads started", About::Other),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    pub fn release(release: &Release, prefs: &Prefs) -> Option<Note> {
        let newer = release.newer.as_ref()?;
        let known = release.step.is_some() || prefs.told_version.as_ref() == Some(&newer.version);
        (!known).then(|| Note {
            title: format!("QLDM {} is available", newer.version),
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

#[derive(Default)]
pub struct Notifier {
    kept: VecDeque<ToastNotification>,
}

fn escaped(text: &str) -> String {
    let text = text.chars().filter(|c| !c.is_control() || *c == '\n').take(300);
    text.fold(String::new(), |mut s, c| {
        match c {
            '&' => s += "&amp;",
            '<' => s += "&lt;",
            '>' => s += "&gt;",
            '"' => s += "&quot;",
            c => s.push(c),
        }
        s
    })
}

fn xml(note: &Note, sound: bool) -> String {
    let one = note.one();
    let id = one.map_or(String::new(), |id| id.to_string());
    let audio = if sound { "" } else { "<audio silent=\"true\"/>" };
    let lines = note
        .text
        .splitn(2, '\n')
        .map(|l| format!("<text>{}</text>", escaped(l)));
    let action = |label: &str, what: &str| format!("<action content=\"{label}\" arguments=\"{what}:{id}\"/>");
    let (click, actions) = match note.about {
        About::Finished if one.is_some() => ("show", action("Open", "open") + &action("Show in folder", "reveal")),
        About::Update => ("about", action("Update", "update") + &action("What's new", "about")),
        _ => ("show", String::new()),
    };
    format!(
        "<toast launch=\"{click}:{id}\"><visual><binding template=\"ToastGeneric\"><text>{}</text>{}</binding></visual><actions>{actions}</actions>{audio}</toast>",
        escaped(&note.title),
        lines.collect::<String>()
    )
}

impl Notifier {
    pub fn show(
        &mut self,
        note: &Note,
        sound: bool,
        clicked: impl Fn(&str, Option<i64>) + Send + 'static,
    ) -> windows::core::Result<()> {
        let document = XmlDocument::new()?;
        document.LoadXml(&HSTRING::from(xml(note, sound)))?;
        let toast = ToastNotification::CreateToastNotification(&document)?;
        toast.Activated(&TypedEventHandler::new(
            move |_, args: windows::core::Ref<'_, windows::core::IInspectable>| {
                let arguments = args.ok()?.cast::<ToastActivatedEventArgs>()?.Arguments()?.to_string();
                let (what, id) = arguments.split_once(':').unwrap_or(("show", ""));
                clicked(what, id.parse().ok());
                Ok(())
            },
        ))?;
        if let Some(id) = note.one() {
            toast.SetTag(&HSTRING::from(id.to_string()))?;
            toast.SetGroup(&HSTRING::from(group()))?;
        }
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)?;
        self.kept.push_back(toast);
        if self.kept.len() > 20 {
            self.kept.pop_front();
        }
        Ok(())
    }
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
        let xml = xml(&note, false);
        assert!(xml.contains("\"about:\"") && xml.contains("\"update:\""), "{xml}");
        XmlDocument::new().unwrap().LoadXml(&HSTRING::from(xml)).unwrap();
        prefs.told_version = Some("0.6.0".into());
        assert!(Watcher::release(&release, &prefs).is_none());
    }

    #[test]
    fn hostile_names_stay_text() {
        let note = Note {
            title: "T".into(),
            text: "a<b>&\"\u{1}\u{202e}.zip".into(),
            ids: vec![7],
            about: About::Finished,
        };
        let xml = xml(&note, false);
        assert!(
            xml.contains("<text>a&lt;b&gt;&amp;&quot;\u{202e}.zip</text>") && xml.contains("open:7"),
            "{xml}"
        );
        XmlDocument::new().unwrap().LoadXml(&HSTRING::from(xml)).unwrap();
    }
}
