//! Tray icon and event loop on Windows and macOS.

use std::sync::Arc;

use tao::event::{Event as Tao, StartCause};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::app::{App, Choice, Event, Tell, menu};
use crate::single::Order;

pub fn run(make: impl FnOnce(Tell) -> Result<Option<App>, String>) -> Result<(), String> {
    let event_loop: EventLoop<Event> = EventLoopBuilder::with_user_event().build();
    #[cfg(target_os = "macos")]
    let event_loop = {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        let mut event_loop = event_loop;
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
        event_loop
    };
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
            // Only on macOS: the application was started once more, or opens links and files.
            Tao::Reopen { .. } => app.on(Event::Order(Order::Show)),
            Tao::Opened { urls } => {
                let links = urls.iter().map(|u| crate::app::plain(u.to_string())).collect();
                app.on(Event::Order(Order::Add(links)));
            }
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
        } => {
            #[cfg(target_os = "macos")]
            let (_, (x, y)) = (position, qldm_system::places::pointer());
            #[cfg(windows)]
            let (x, y) = (position.x as i32, position.y as i32);
            Some(Order::Panel(x, y))
        }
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
        // Only its shape counts, macOS gives it the color of the menu bar.
        #[cfg(target_os = "macos")]
        if let Some(p) = qldm_system::previews::decoded(include_bytes!("../assets/menubar.png"))
            && let Ok(icon) = tray_icon::Icon::from_rgba(p.points, p.width, p.height)
        {
            builder = builder.with_icon_templated(icon);
        }
        // The icon of the program itself, set in build.rs.
        #[cfg(windows)]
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
