//! Notifications of the Linux desktops.

use notify_rust::{Hint, Notification, Urgency};
use qldm_language::t;

use crate::notes::{About, Note};
use crate::shell::APP_ID;

#[derive(Default)]
pub struct Notifier {}

/// Servers may show the text as markup.
fn escaped(text: &str) -> String {
    let text = text.chars().filter(|c| !c.is_control() || *c == '\n').take(300);
    text.fold(String::new(), |mut s, c| {
        match c {
            '&' => s += "&amp;",
            '<' => s += "&lt;",
            '>' => s += "&gt;",
            c => s.push(c),
        }
        s
    })
}

fn made(note: &Note, sound: bool) -> Notification {
    let mut n = Notification::new();
    n.appname("QLDM")
        .summary(&note.title)
        .body(&escaped(&note.text))
        .icon(APP_ID)
        .hint(Hint::DesktopEntry(APP_ID.into()))
        .urgency(Urgency::Normal);
    match note.about {
        About::Finished if note.one().is_some() => {
            n.action("default", t!("Show"));
            n.action("open", t!("Open")).action("reveal", t!("Show in folder"));
        }
        About::Update => {
            n.action("default", t!("Show"));
            n.action("update", t!("Update")).action("about", t!("What's new"));
        }
        _ => {
            n.action("default", t!("Show"));
        }
    }
    match (sound, note.about) {
        (false, _) => n.hint(Hint::SuppressSound(true)),
        (true, About::Finished) => n.hint(Hint::SoundName("complete".into())),
        (true, _) => n.hint(Hint::SoundName("message".into())),
    };
    n.finalize()
}

impl Notifier {
    pub fn show(
        &mut self,
        note: &Note,
        sound: bool,
        clicked: impl Fn(&str, Option<i64>) + Send + 'static,
    ) -> std::io::Result<()> {
        let (n, id, update) = (made(note, sound), note.one(), note.about == About::Update);
        // Waits until the notification is closed.
        let waiting = move || match n.show() {
            Ok(shown) => shown.wait_for_action(|what| match what {
                "__closed" => {}
                "default" if update => clicked("about", id),
                "default" => clicked("show", id),
                what => clicked(what, id),
            }),
            Err(e) => qldm_system::log::note(&format!("notification failed: {e}")),
        };
        std::thread::Builder::new().spawn(waiting).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_names_stay_text() {
        let note = Note {
            title: "T".into(),
            text: "a<b>&\"\u{1}.zip".into(),
            ids: vec![7],
            about: About::Finished,
        };
        let n = made(&note, true);
        assert_eq!(n.body, "a&lt;b&gt;&amp;\".zip");
        assert_eq!(
            n.actions,
            ["default", "Show", "open", "Open", "reveal", "Show in folder"]
        );
    }
}
