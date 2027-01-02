//! Common controls.

use qldm_language::{is_from_right, is_rtl, t};
use std::rc::Rc;

use gpui::{
    AnyElement, App, BoxShadow, Canvas, ClickEvent, Context, Div, ElementId, Entity, FocusHandle, Focusable, Hsla,
    InteractiveElement, Interactivity, IntoElement, ParentElement, PathPromptOptions, RenderOnce, Role, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement, StyleRefinement, Styled, Svg, Toggled, Window, canvas, div,
    hsla, point, prelude::*, px, svg,
};
use gpui_component::input::{Input, InputState};
use gpui_component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, Selectable, Sizable};

use crate::assets;
use crate::look::{Look, Type, look};
use crate::side::Side as _;

pub type Choose = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub type Click = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub fn icon(name: &str, size: f32, colour: Hsla) -> Svg {
    svg()
        .path(assets::path(name))
        .size(px(size))
        .flex_none()
        .text_color(colour)
}

pub fn shadow(l: &Look) -> Vec<BoxShadow> {
    let soft = |y: f32, blur: f32, alpha: f32| BoxShadow {
        color: hsla(0., 0., 0., alpha),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    };
    let edge = BoxShadow {
        color: if l.dark {
            hsla(0., 0., 1., 0.11)
        } else {
            hsla(0., 0., 0., 0.12)
        },
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.),
        inset: false,
    };
    let mut all = if l.dark {
        vec![soft(18., 50., 0.55), edge]
    } else {
        vec![soft(14., 44., 0.18), edge]
    };
    all.extend(l.rim());
    all
}

pub trait Says {
    fn says(self, text: impl Into<SharedString>) -> Stateful<Div>;
    fn read_as(self, text: impl Into<SharedString>) -> Stateful<Div>;
}

pub fn still<V: gpui::Render>(view: &Entity<V>, window: &Window) -> AnyElement {
    let whole = StyleRefinement::default().size_full();
    if window.is_a11y_active() {
        div().size_full().child(view.clone()).into_any_element()
    } else {
        view.clone().cached(whole).into_any_element()
    }
}

pub fn trouble(text: Option<&String>, cx: &App) -> Option<impl IntoElement + use<>> {
    let (text, colour): (SharedString, _) = (text?.clone().into(), look(cx).bad);
    Some(
        div()
            .id("trouble")
            .role(Role::Alert)
            .aria_label(text.clone())
            .mt(px(14.))
            .text_color(colour)
            .child(para(text)),
    )
}

/// A text of several lines. GPUI breaks lines from left to right, so the words of other languages are placed one by one;
/// words of the other direction that follow each other remain together.
pub fn para(text: impl Into<SharedString>) -> AnyElement {
    let text = text.into();
    let words = |text: &str| text.chars().any(is_from_right);
    if !is_rtl() || !text.trim().contains(' ') || !words(&text) {
        return text.into_any_element();
    }
    let plain: String = text
        .chars()
        .filter(|c| !matches!(c, '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}'))
        .collect();
    let mut units: Vec<(bool, String)> = Vec::new();
    for word in plain.split_whitespace() {
        match units.last_mut() {
            Some((false, unit)) if !words(word) => *unit = format!("{unit} {word}"),
            _ => units.push((words(word), word.to_owned())),
        }
    }
    let units = units.into_iter().map(|(right, unit)| match right {
        true => format!("\u{202b}{unit}\u{202c}"),
        false => unit,
    });
    div()
        .row()
        .flex_wrap()
        .gap_x(px(4.))
        .children(units.map(|unit| div().max_w_full().child(unit)))
        .into_any_element()
}

pub fn ruler<V: 'static>(tell: fn(&mut V, f32, &mut Context<V>), cx: &Context<V>) -> Canvas<()> {
    let this = cx.entity().downgrade();
    canvas(
        move |bounds, _, cx| {
            let _ = this.update(cx, |view, cx| tell(view, bounds.size.height.into(), cx));
        },
        |_, _, _, _| (),
    )
}

/// A surface that moves the window.
pub fn drags(surface: Stateful<Div>) -> Stateful<Div> {
    #[cfg(windows)]
    return surface.window_control_area(gpui::WindowControlArea::Drag);
    #[cfg(unix)]
    return surface
        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.start_window_move())
        .on_click(|e: &gpui::ClickEvent, window, _| {
            if e.click_count() == 2 && window.is_resizable() {
                window.zoom_window();
            }
        });
}

pub fn grip(height: f32) -> Stateful<Div> {
    let place = div().id("grip").absolute().top_0().left_0().right_0().h(px(height));
    drags(place)
}

/// Shows a scroll bar beside `area`, which scrolls with `scroll`.
#[track_caller]
pub fn with_bar(scroll: &ScrollHandle, area: impl IntoElement) -> gpui::Div {
    use gpui_component::scroll::ScrollableElement;
    div().relative().child(area).vertical_scrollbar(scroll)
}

pub fn reveal(scroll: &ScrollHandle, (top, height): (f32, f32)) {
    let (offset, view) = (scroll.offset(), f32::from(scroll.bounds().size.height));
    let from = -f32::from(offset.y);
    let to = if top < from {
        top
    } else if top + height > from + view {
        top + height - view
    } else {
        from
    };
    scroll.set_offset(point(offset.x, px(-to)));
}

pub fn one_folder() -> PathPromptOptions {
    PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(t!("Choose").into()),
    }
}

impl Says for Div {
    fn says(self, text: impl Into<SharedString>) -> Stateful<Div> {
        let text = text.into();
        self.read_as(text.clone()).child(para(text))
    }

    fn read_as(self, text: impl Into<SharedString>) -> Stateful<Div> {
        let text = text.into();
        self.id(SharedString::from(format!("said: {text}")))
            .role(Role::Label)
            .aria_label(text.clone())
            .aria_value(text)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Weight {
    Key,
    Plain,
    Quiet,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    name: SharedString,
    icon: Option<&'static str>,
    weight: Weight,
    height: f32,
    side: f32,
    disabled: bool,
    tip: bool,
    strong: bool,
    focus: Option<FocusHandle>,
    click: Option<Click>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        let name: SharedString = label.into();
        let (icon, weight, height) = (None, Weight::Plain, 34.);
        Button {
            id: id.into(),
            label: Some(name.clone()),
            name,
            icon,
            weight,
            height,
            side: 14.,
            disabled: false,
            tip: false,
            strong: true,
            focus: None,
            click: None,
        }
    }

    pub fn icon_only(id: impl Into<ElementId>, icon: &'static str, name: impl Into<SharedString>) -> Self {
        let name = name.into();
        let (icon, weight, height) = (Some(icon), Weight::Quiet, 34.);
        Button {
            id: id.into(),
            label: None,
            name,
            icon,
            weight,
            height,
            side: 14.,
            disabled: false,
            tip: true,
            strong: true,
            focus: None,
            click: None,
        }
    }

    pub fn about(mut self, what: &str) -> Self {
        self.name = format!("{}: {what}", self.name).into();
        self
    }

    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn key(mut self) -> Self {
        self.weight = Weight::Key;
        self
    }

    pub fn quiet(mut self) -> Self {
        self.weight = Weight::Quiet;
        self
    }

    pub fn wide(mut self, side: f32) -> Self {
        self.side = side;
        self
    }

    pub fn focus(mut self, handle: &FocusHandle) -> Self {
        self.focus = Some(handle.clone().tab_index(0).tab_stop(true));
        self
    }

    pub fn plain_text(mut self) -> Self {
        (self.strong, self.side) = (false, 11.);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let l = look(cx);
        let (ground, over, ink) = match self.weight {
            Weight::Key => (l.key, l.key.opacity(0.88), l.on_key),
            Weight::Plain => (l.up2, l.up3, l.ink),
            Weight::Quiet => (gpui::transparent_black(), l.up2, l.dim),
        };
        let (ring, strong) = (l.ink, l.ink);
        let gap = if self.weight == Weight::Key { l.on_key } else { ink };
        let (only, quiet) = (self.label.is_none(), self.weight == Weight::Quiet);
        let name = self.name.clone();
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.name)
            .row()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .h(px(self.height))
            .rounded(l.capsule(9.))
            .when(self.weight == Weight::Plain, |d| d.rim(l))
            .border_2()
            .border_color(gpui::transparent_black())
            .map(|d| {
                if only {
                    d.w(px(self.height))
                } else {
                    d.px(px(self.side))
                }
            })
            .bg(ground)
            .text_color(ink)
            .text_size(px(13.))
            .when(self.strong, |d| d.strong())
            .whitespace_nowrap()
            .when_some(self.icon, |d, i| d.child(icon(i, 16., gap)))
            .children(self.label)
            .map(|d| match self.click.filter(|_| !self.disabled) {
                Some(click) => d
                    .map(|d| match &self.focus {
                        Some(handle) => d.track_focus(handle),
                        None => d.focusable().tab_index(0),
                    })
                    .cursor_pointer()
                    .hover(move |s| {
                        if quiet {
                            s.bg(over).text_color(strong)
                        } else {
                            s.bg(over)
                        }
                    })
                    .active(|s| s.opacity(0.8))
                    .focus_visible(move |s| s.border_color(ring))
                    .on_click(move |e, w, cx| {
                        cx.stop_propagation();
                        click(e, w, cx)
                    }),
                None => d.opacity(0.45),
            })
            .when(self.tip, |d| {
                d.tooltip(move |w, cx| Tooltip::new(name.clone()).build(w, cx))
            })
    }
}

pub fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let l = look(cx);
    let (over, ring) = (
        if on { l.key.opacity(0.88) } else { l.up3 },
        if on { l.faint } else { l.ink },
    );
    let label: SharedString = label.into();
    div()
        .id(id.into())
        .key_context("Choice")
        .role(Role::RadioButton)
        .aria_label(label.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .row()
        .flex_none()
        .items_center()
        .gap(px(7.))
        .h(px(30.))
        .px(px(11.))
        .rounded(l.capsule(8.))
        .when(!on, |d| d.rim(l))
        .border_2()
        .border_color(gpui::transparent_black())
        .whitespace_nowrap()
        .bg(if on { l.key } else { l.up2 })
        .text_color(if on { l.on_key } else { l.ink })
        .when(on, |d| d.strong())
        .focusable()
        .tab_index(0)
        .cursor_pointer()
        .hover(move |s| s.bg(over))
        .focus_visible(move |s| s.border_color(ring))
        .on_click(click)
        .child(div().min_w_0().truncate().child(label))
}

pub fn tile(name: &'static str, colour: Hsla, size: f32, cx: &App) -> impl IntoElement {
    let l = look(cx);
    let ground = l.tint(colour, 0.2);
    div()
        .row()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(10.))
        .rim(l)
        .bg(ground)
        .child(icon(name, 20., colour))
}

pub fn one_line(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .child(text.into())
}

pub fn heading(text: &'static str, right: Option<AnyElement>, cx: &App) -> gpui::Stateful<gpui::Div> {
    let dim = look(cx).dim;
    div()
        .id(text)
        .role(Role::Heading)
        .aria_label(text)
        .aria_level(2)
        .row()
        .items_end()
        .justify_between()
        .size_full()
        .pb(px(7.))
        .text_color(dim)
        .child(div().strong().child(text))
        .children(right)
}

pub fn field(name: &'static str, input: &Entity<InputState>, window: &Window, cx: &App) -> Div {
    let l = look(cx);
    let on = input.read(cx).focus_handle(cx).is_focused(window);
    let ring = BoxShadow {
        color: l.key,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.),
        inset: false,
    };
    let input = Input::new(input)
        .appearance(false)
        .aria_label(name)
        .text_size(px(14.))
        .px(px(0.));
    div()
        .row()
        .items_center()
        .gap(px(10.))
        .h(px(40.))
        .px(px(13.))
        .rounded(l.capsule(10.))
        .bg(l.bg)
        .border_1()
        .border_color(if on { l.key } else { l.line })
        // A shadow would show through the translucent background.
        .when(on && !l.glass, |d| d.shadow(vec![ring]))
        .child(div().flex_1().min_w_0().child(input))
}

pub fn label(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_color(look(cx).dim).pb(px(6.)).child(text.into())
}

/// The bar for several `tab`s
pub fn tabs(l: &Look) -> Stateful<Div> {
    div()
        .id("tabs")
        .role(Role::TabList)
        .row()
        .flex_none()
        .gap(px(4.))
        .p(px(3.))
        .rounded(l.capsule(9.))
        .rim(l)
        .bg(l.up2)
}

pub fn tab(name: &'static str, on: bool, l: &Look) -> Stateful<Div> {
    let ring = l.ink;
    div()
        .id(name)
        .role(Role::Tab)
        .aria_label(name)
        .aria_selected(on)
        .focusable()
        .tab_index(0)
        .flex_1()
        .row()
        .justify_center()
        .rounded(l.capsule(7.))
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .whitespace_nowrap()
        .text_color(if on { l.ink } else { l.dim })
        .when(on, |d| d.bg(if l.glass { l.up3 } else { l.bg }).strong())
        .focus_visible(move |s| s.border_color(ring))
        .child(name)
}

fn turned(id: impl Into<ElementId>, role: Role, name: SharedString, on: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        .key_context("Choice")
        .role(role)
        .aria_label(name)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .focusable()
        .tab_index(0)
        .cursor_pointer()
}

pub fn switch(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    on: bool,
    cx: &App,
    set: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let l = look(cx).clone();
    turned(id, Role::Switch, name.into(), on)
        .row()
        .flex_none()
        .items_center()
        .w(px(40.))
        .h(px(22.))
        .p(px(2.))
        .rounded(px(11.))
        .border_1()
        .border_color(if on { l.key } else { l.faint })
        .bg(if on { l.key } else { gpui::transparent_black() })
        .map(|d| if on { d.justify_end() } else { d })
        .focus_visible(|s| s.border_color(l.colours[4]))
        .on_click(move |_, w, cx| set(!on, w, cx))
        .child(
            div()
                .size(px(if on { 16. } else { 12. }))
                .mx(px(if on { 0. } else { 2. }))
                .rounded_full()
                .bg(if on { l.on_key } else { l.faint }),
        )
}

pub fn check(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    on: bool,
    cx: &App,
    set: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let l = look(cx).clone();
    let name = name.into();
    turned(id, Role::CheckBox, name.clone(), on)
        .row()
        .items_center()
        .gap(px(9.))
        .min_w_0()
        .rounded(px(6.))
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(|s| s.border_color(l.ink))
        .on_click(move |_, w, cx| set(!on, w, cx))
        .child(
            div()
                .row()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(17.))
                .rounded(px(5.))
                .border_1()
                .border_color(if on { l.key } else { l.faint })
                .when(on, |d| d.bg(l.key).child(icon("ok", 13., l.on_key))),
        )
        .child(one_line(name))
}

/// A check box without a visible name, for a table. The whole area can be clicked.
pub fn tick(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    on: Toggled,
    cx: &App,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let l = look(cx).clone();
    let empty = on == Toggled::False;
    turned(id, Role::CheckBox, name.into(), !empty)
        .aria_toggled(on)
        .group("tick")
        .row()
        .flex_none()
        .items_center()
        .justify_center()
        .h_full()
        .on_click(move |e, w, cx| {
            cx.stop_propagation();
            click(e, w, cx)
        })
        .child(
            div()
                .row()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(16.))
                .rounded(px(5.))
                .border_1()
                .border_color(if empty { l.faint.opacity(0.55) } else { l.key })
                .when(empty, |d| d.group_hover("tick", |s| s.border_color(l.ink)))
                .when(!empty, |d| d.bg(l.key))
                .map(|d| match on {
                    Toggled::True => d.child(icon("ok", 12., l.on_key)),
                    Toggled::Mixed => d.child(div().w(px(8.)).h(px(2.)).rounded_full().bg(l.on_key)),
                    Toggled::False => d,
                }),
        )
}

/// A circle for the choice of a color
pub fn swatch(
    name: &'static str,
    color: gpui::Hsla,
    on: bool,
    cx: &App,
    choose: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let l = look(cx).clone();
    turned(name, Role::RadioButton, name.into(), on)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded_full()
        .border(px(2.))
        .border_color(if on { l.ink } else { gpui::transparent_black() })
        .focus_visible(|s| s.border_color(l.colours[4]))
        .on_click(move |_, w, cx| choose(w, cx))
        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(name).build(window, cx))
        .child(div().size(px(18.)).rounded_full().bg(color))
}

pub fn option(
    id: impl Into<ElementId>,
    title: &'static str,
    text: &'static str,
    on: bool,
    cx: &App,
    choose: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let l = look(cx).clone();
    turned(id, Role::RadioButton, title.into(), on)
        .row()
        .gap(px(14.))
        .px(px(16.))
        .py(px(12.))
        .rounded(l.round(12.))
        .border_1()
        .border_color(if on { l.line } else { gpui::transparent_black() })
        .map(|d| {
            if on {
                d.bg(l.up)
            } else {
                d.hover(|s| s.bg(l.up.opacity(0.5)))
            }
        })
        .focus_visible(|s| s.border_color(l.ink))
        .on_click(move |_, w, cx| choose(w, cx))
        .child(
            div()
                .flex_none()
                .mt(px(1.))
                .size(px(18.))
                .rounded_full()
                .map(|d| match on {
                    true => d.border(px(5.5)).border_color(l.key),
                    false => d.border(px(1.5)).border_color(l.faint),
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(14.)).strong().child(para(title)))
                .child(div().text_color(l.dim).child(para(text))),
        )
}

pub fn entry(name: impl Into<SharedString>, picture: Option<&str>, cx: &App) -> PopupMenuItem {
    let item = PopupMenuItem::new(name);
    match picture {
        Some(p) => item.icon(self::picture(p, cx)),
        None => item,
    }
}

/// The icon of an entry in a menu
pub fn picture(name: &str, cx: &App) -> Icon {
    let icon = Icon::empty().path(assets::path(name));
    icon.with_size(px(16.)).text_color(look(cx).dim)
}

#[derive(IntoElement)]
pub struct Opener {
    body: Stateful<Div>,
    open: bool,
}

impl Styled for Opener {
    fn style(&mut self) -> &mut StyleRefinement {
        self.body.style()
    }
}

impl InteractiveElement for Opener {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.body.interactivity()
    }
}

impl Selectable for Opener {
    fn selected(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    fn is_selected(&self) -> bool {
        self.open
    }
}

impl DropdownMenu for Opener {}

impl RenderOnce for Opener {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let ground = look(cx).up3;
        self.body.when(self.open, |d| d.bg(ground))
    }
}

pub fn pick(
    id: &'static str,
    name: &'static str,
    chosen: impl Into<SharedString>,
    choices: Vec<(SharedString, bool)>,
    cx: &App,
    choose: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> AnyElement {
    pick_among(id, name, chosen, (choices, usize::MAX), cx, choose)
}

/// As `pick`, but only the first choices can be selected. The number says how many.
pub fn pick_among(
    id: &'static str,
    name: &'static str,
    chosen: impl Into<SharedString>,
    (choices, ready): (Vec<(SharedString, bool)>, usize),
    cx: &App,
    choose: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let l = look(cx).clone();
    let (chosen, choose): (SharedString, Choose) = (chosen.into(), Rc::new(choose));
    let body = div()
        .id(id)
        .role(Role::Button)
        .aria_label(format!("{name}: {chosen}"))
        .row()
        .flex_none()
        .items_center()
        .gap(px(7.))
        .h(px(30.))
        .ps(px(11.))
        .pe(px(8.))
        .rounded(l.capsule(8.))
        .rim(&l)
        .border_2()
        .border_color(gpui::transparent_black())
        .bg(l.up2)
        .text_color(l.ink)
        .whitespace_nowrap()
        .focusable()
        .tab_index(0)
        .cursor_pointer()
        .hover(|s| s.bg(l.up3))
        .focus_visible(|s| s.border_color(l.ink))
        .child(chosen)
        .child(icon("down", 16., l.dim));
    Opener { body, open: false }
        .dropdown_menu(choices_menu(choices, ready, choose))
        .into_any_element()
}

/// An icon button that opens a menu
pub fn menu_button(id: &'static str, picture: &'static str, name: &'static str, cx: &App) -> Opener {
    let l = look(cx).clone();
    let body = div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .row()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(30.))
        .rounded(l.capsule(9.))
        .border_2()
        .border_color(gpui::transparent_black())
        .focusable()
        .tab_index(0)
        .cursor_pointer()
        .hover(|s| s.bg(l.up2))
        .focus_visible(|s| s.border_color(l.ink))
        .tooltip(move |w, cx| Tooltip::new(name).build(w, cx))
        .child(icon(picture, 16., l.dim));
    Opener { body, open: false }
}

pub fn choices_menu(
    choices: Vec<(SharedString, bool)>,
    ready: usize,
    choose: Choose,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |mut menu, _, cx| {
        if choices.len() > 12 {
            menu = menu.scrollable(true).max_h(px(380.));
        }
        for (i, (name, on)) in choices.iter().enumerate() {
            let choose = choose.clone();
            menu = menu.item(
                entry(name.clone(), None, cx)
                    .checked(*on)
                    .disabled(i >= ready)
                    .on_click(move |_, w, cx| choose(i, w, cx)),
            );
        }
        menu
    }
}

/// The button that opens the list of an editable field.
pub fn arrow(
    id: &'static str,
    name: &'static str,
    chosen: SharedString,
    choices: Vec<(SharedString, bool)>,
    cx: &App,
    choose: Choose,
) -> AnyElement {
    let l = look(cx);
    let body = div()
        .id(id)
        .role(Role::Button)
        .aria_label(format!("{name}: {chosen}"))
        .row()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(26.))
        .rounded(l.capsule(6.))
        .border_2()
        .border_color(gpui::transparent_black())
        .focusable()
        .tab_index(0)
        .cursor_pointer()
        .hover(|s| s.bg(l.up3))
        .focus_visible(|s| s.border_color(l.ink))
        .child(icon("down", 16., l.dim));
    Opener { body, open: false }
        .dropdown_menu_with_anchor(gpui::Anchor::TopRight, choices_menu(choices, usize::MAX, choose))
        .into_any_element()
}

pub fn card(name: impl Into<SharedString>, width: f32, window: &Window, cx: &App) -> Stateful<Div> {
    let l = look(cx);
    let above = crate::desk::is_main(window, cx);
    div()
        .id("card")
        .role(Role::Dialog)
        .aria_label(name.into())
        .key_context("QLDM")
        .relative()
        .flex()
        .flex_col()
        .w(px(width))
        .max_w_full()
        .text_color(l.ink)
        .body()
        .when(above, |d| d.bg(l.sheet).rounded(l.round(14.)).shadow(shadow(l)))
}
