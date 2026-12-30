//! Export and import of the settings and the list.

use std::path::PathBuf;

use gpui::{AnyElement, Context, Window, prelude::*};
use qldm_ipc::{Reply, Request};
use qldm_language::{n, t};
use qldm_system::prefs::Prefs;

use super::{SettingsPage, group, line};
use crate::kit::Button;
use crate::look;
use crate::side::Side as _;
use crate::{omni, text};

impl SettingsPage {
    pub(super) fn backup(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let export = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| this.export(cx));
        let import = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, window, cx| this.import(window, cx));
        let export = Button::new("export", t!("Export…")).height(30.).on_click(export);
        let import = Button::new("import", t!("Import…")).height(30.).on_click(import);
        vec![
            group(t!("Backup"), cx),
            line(
                t!("Settings and list"),
                t!(
                    "Passwords and cookies are not exported. Links can also be imported from text files and from IDM (.ef2)."
                ),
                gpui::div().row().gap(gpui::px(8.)).child(export).child(import),
                cx,
            ),
        ]
    }

    fn export(&self, cx: &mut Context<Self>) {
        let (dir, prefs) = {
            let store = self.store.read(cx);
            (
                store.usual_folder(),
                serde_json::to_value(&store.prefs).unwrap_or_default(),
            )
        };
        let day = jiff::ZonedDateTime::now().strftime("%Y-%m-%d").to_string();
        let answer = cx.prompt_for_new_path(&dir, Some(&format!("QLDM {day}.json")));
        let store = self.store.clone();
        cx.spawn(async move |_, cx: &mut gpui::AsyncApp| {
            let Ok(Ok(Some(path))) = answer.await else { return };
            store.update(cx, |store, cx| {
                store.ask(Request::Export { path, prefs }, cx, |store, answer, cx| {
                    let words = match answer {
                        Ok(Reply::Count(count)) => {
                            n!(
                                count,
                                "Settings and 1 download exported.",
                                "Settings and {n} downloads exported."
                            )
                        }
                        Ok(_) => return,
                        Err(e) => t!("Export failed: {e}."),
                    };
                    store.say(words, None, cx);
                });
            });
        })
        .detach();
    }

    fn import(&self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("Import").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut files))) = answer.await else { return };
            let Some(file) = files.pop() else { return };
            let _ = this.update_in(cx, |this: &mut Self, window, cx| this.take(file, window, cx));
        })
        .detach();
    }

    fn take(&self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        const LARGEST: u64 = 16 << 20;
        let is_backup = file.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
        if !is_backup {
            let is_small = std::fs::metadata(&file).is_ok_and(|m| m.len() <= LARGEST);
            let bytes = is_small.then(|| std::fs::read(&file).ok()).flatten();
            let links = text::links_of_file(&bytes.unwrap_or_default());
            return self.store.update(cx, |store, cx| match links.is_empty() {
                true => store.say(t!("No links found."), None, cx),
                false => omni::add(store, links, cx),
            });
        }
        let found = self.store.read(cx).call(Request::Import(file), cx);
        let store = self.store.clone();
        cx.spawn_in(window, async move |_, cx| {
            let found = found.await;
            let _ = cx.update(|window, cx| {
                store.update(cx, |store, cx| {
                    let words = match found {
                        Ok(Reply::Imported(found)) => {
                            if let Ok(prefs) = serde_json::from_value::<Prefs>(found.prefs) {
                                store.prefer(|now| now.import(prefs), cx);
                            }
                            n!(
                                found.added,
                                "Settings and 1 download imported.",
                                "Settings and {n} downloads imported."
                            )
                        }
                        Ok(_) => return,
                        Err(e) => t!("Import failed: {e}."),
                    };
                    store.say(words, None, cx);
                });
                look::choose(&store.read(cx).prefs.clone(), window.appearance(), cx);
            });
        })
        .detach();
    }
}
