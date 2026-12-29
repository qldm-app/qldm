//! Tray icon and event loop on Windows.

use std::sync::Arc;

use tao::event::{Event as Tao, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::app::{App, Choice, Event, MENU, Tell};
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

impl Tray {
    pub fn new(tell: &Tell) -> Option<Tray> {
        let menu = Menu::new();
        let mut choices: Vec<(String, Choice)> = Vec::new();
        for (i, group) in MENU.iter().enumerate() {
            if i > 0 {
                let _ = menu.append(&PredefinedMenuItem::separator());
            }
            for (choice, label) in *group {
                let _ = menu.append(&MenuItem::with_id(*label, label, true, None));
                choices.push(((*label).into(), *choice));
            }
        }
        let send = tell.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            if let Some((_, choice)) = choices.iter().find(|(id, _)| e.id().as_ref() == id) {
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
            .with_menu(Box::new(menu))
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

    pub fn say(&self, text: String) {
        let _ = self.0.set_tooltip(Some(text));
    }
}
