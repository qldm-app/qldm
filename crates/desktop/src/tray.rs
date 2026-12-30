//! Tray icon and event loop on Windows.

use std::sync::Arc;

use tao::event::{Event as Tao, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::app::{App, Choice, Event, Tell, menu};
use crate::single::Order;

pub fn run(make: impl FnOnce(Tell) -> Result<Option<App>, String>) -> Result<(), String> {
    let event_loop = EventLoopBuilder::<Event>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let tell = Arc::new(move |event| drop(proxy.send_event(event)));
    let Some(mut app) = make(tell)? else {
        return Ok(());
    };
    event_loop.run(move |event, _, flow| {
        match event {
            Tao::NewEvents(StartCause::Init) => app.begin(),
            Tao::NewEvents(StartCause::ResumeTimeReached { .. }) => app.ask(None),
            Tao::UserEvent(event) => app.on(event),
            _ => {}
        }
        *flow = match app.again {
            _ if app.ended => ControlFlow::Exit,
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        };
    })
}

pub struct Tray(TrayIcon);

fn clicked(event: TrayIconEvent) -> Option<Order> {
    match event {
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            position,
            ..
        } => Some(Order::Panel(position.x as i32, position.y as i32)),
        TrayIconEvent::DoubleClick {
            button: MouseButton::Left,
            ..
        } => Some(Order::Show),
        _ => None,
    }
}

fn translated() -> Menu {
    let all = Menu::new();
    for (i, group) in menu().iter().enumerate() {
        if i > 0 {
            let _ = all.append(&PredefinedMenuItem::separator());
        }
        for (choice, label) in group {
            let _ = all.append(&MenuItem::with_id(format!("{choice:?}"), label, true, None));
        }
    }
    all
}

impl Tray {
    pub fn new(tell: &Tell) -> Option<Tray> {
        let choices: Vec<Choice> = menu().iter().flatten().map(|(choice, _)| *choice).collect();
        let send = tell.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            if let Some(choice) = choices.iter().find(|c| e.id().as_ref() == format!("{c:?}")) {
                send(Event::Menu(*choice));
            }
        })));
        let send = tell.clone();
        TrayIconEvent::set_event_handler(Some(move |e| {
            if let Some(order) = clicked(e) {
                send(Event::Order(order));
            }
        }));
        let mut builder = TrayIconBuilder::new()
            .with_menu(Box::new(translated()))
            .with_menu_on_left_click(false)
            .with_tooltip("QLDM");
        // The icon of the program itself, set in build.rs.
        if let Ok(icon) = tray_icon::Icon::from_resource(1, None) {
            builder = builder.with_icon(icon);
        }
        builder.build().ok().map(Tray)
    }

    pub fn is_there(&self) -> bool {
        true
    }

    /// Shows the menu in the current language.
    pub fn translate(&self) {
        self.0.set_menu(Some(Box::new(translated())));
    }

    pub fn say(&self, text: String) {
        let _ = self.0.set_tooltip(Some(text));
    }
}
