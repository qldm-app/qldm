//! Windows notifications.

use qldm_language::t;
use std::collections::VecDeque;

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastActivatedEventArgs, ToastNotification, ToastNotificationManager};
use windows::core::{HSTRING, Interface};

use crate::notes::{About, Note};
use crate::shell::APP_ID;

fn group() -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    qldm_ipc::data_dir().unwrap_or_default().hash(&mut hasher);
    format!("{:016x}", hasher.finish())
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
        About::Finished if one.is_some() => (
            "show",
            action(t!("Open"), "open") + &action(t!("Show in folder"), "reveal"),
        ),
        About::Update => (
            "about",
            action(t!("Update"), "update") + &action(t!("What's new"), "about"),
        ),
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

    fn loads(xml: String) {
        XmlDocument::new().unwrap().LoadXml(&HSTRING::from(xml)).unwrap();
    }

    #[test]
    fn an_update_has_buttons() {
        let note = Note {
            title: "QLDM 0.6.0 is available".into(),
            text: "Schedules.".into(),
            ids: Vec::new(),
            about: About::Update,
        };
        let xml = xml(&note, false);
        assert!(xml.contains("\"about:\"") && xml.contains("\"update:\""), "{xml}");
        loads(xml);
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
        loads(xml);
    }
}
