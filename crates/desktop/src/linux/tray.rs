//! Tray icon and event loop on Linux. The desktop draws the icon and its menu.

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::StandardItem;
use ksni::{Icon, MenuItem, ToolTip};

use crate::app::{App, Event, Tell};
use crate::single::Order;

pub fn run(make: impl FnOnce(Tell) -> Result<Option<App>, String>) -> Result<(), String> {
    let (send, events) = mpsc::channel();
    let Some(mut app) = make(Arc::new(move |event| drop(send.send(event))))? else {
        return Ok(());
    };
    app.begin();
    while !app.ended {
        let event = match app.again {
            Some(at) => events.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => events.recv().map_err(Into::into),
        };
        match event {
            Ok(event) => app.on(event),
            Err(mpsc::RecvTimeoutError::Timeout) => app.ask(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    Ok(())
}

struct Item {
    tell: Tell,
    text: String,
    there: Arc<AtomicBool>,
}

fn picture() -> Vec<Icon> {
    let decoded = qldm_system::previews::decoded(include_bytes!("../../assets/icon.png"));
    let icon = decoded.map(|mut p| {
        // From blue, green, red, alpha to the reverse order.
        p.points.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.reverse());
        Icon {
            width: p.width as i32,
            height: p.height as i32,
            data: p.points,
        }
    });
    icon.into_iter().collect()
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "qldm".into()
    }
    fn title(&self) -> String {
        "QLDM".into()
    }
    fn icon_pixmap(&self) -> Vec<Icon> {
        picture()
    }
    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.text.clone(),
            ..Default::default()
        }
    }
    fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
        (self.tell)(Event::Order(Order::Show));
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items = Vec::new();
        for (i, group) in crate::app::menu().iter().enumerate() {
            if i > 0 {
                items.push(MenuItem::Separator);
            }
            for (choice, label) in group.iter().copied() {
                items.push(MenuItem::Standard(StandardItem {
                    label: label.into(),
                    activate: Box::new(move |item: &mut Item, _| (item.tell)(Event::Menu(choice))),
                    ..Default::default()
                }));
            }
        }
        items
    }
    fn tray_available(&self) {
        self.there.store(true, SeqCst);
    }
    fn tray_unavailable(&self, _: ksni::Error) -> bool {
        self.there.store(false, SeqCst);
        true
    }
}

pub struct Tray {
    item: Handle<Item>,
    there: Arc<AtomicBool>,
}

impl Tray {
    /// The desktop may start its tray later than this program.
    pub fn new(tell: &Tell) -> Option<Tray> {
        let there = Arc::new(AtomicBool::new(true));
        let item = Item {
            tell: tell.clone(),
            text: "QLDM".into(),
            there: there.clone(),
        };
        let made = item.assume_sni_available(true).spawn();
        if let Err(e) = &made {
            qldm_system::log::note(&format!("no tray icon: {e}"));
        }
        made.ok().map(|item| Tray { item, there })
    }

    pub fn is_there(&self) -> bool {
        self.there.load(SeqCst)
    }

    pub fn translate(&self) {
        self.item.update(|_| ());
    }

    pub fn say(&self, text: String) {
        self.item.update(|item| item.text = text);
    }
}
