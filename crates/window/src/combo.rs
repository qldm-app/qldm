//! Editable field with a list of common values.

use qldm_language::t;
use std::ops::RangeInclusive;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, ElementId, Entity, Focusable, IntoElement, RenderOnce, Role, SharedString, Subscription,
    Window, div, prelude::*, px,
};
use gpui_component::input::{Input, InputEvent, InputState};

use crate::kit::{Choose, arrow};
use crate::look::{Type, look};
use crate::side::Side as _;
use crate::text;

/// Applies the entered text. Returns it as it is displayed, or an error message.
type Enter = Rc<dyn Fn(&str, &mut App) -> Result<String, String>>;

struct Typing {
    input: Entity<InputState>,
    shown: SharedString,
    enter: Enter,
    trouble: Option<SharedString>,
    _news: [Subscription; 2],
}

impl Typing {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        let news = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, input, event: &InputEvent, window, cx| match event {
                InputEvent::Focus => input.update(cx, |i, cx| i.select_all(window, cx)),
                InputEvent::PressEnter { .. } => this.apply(false, window, cx),
                InputEvent::Blur => this.apply(true, window, cx),
                InputEvent::Change => {
                    if this.trouble.take().is_some() {
                        cx.notify();
                    }
                }
            },
        );
        // The page can be left before the field reports that it lost the focus.
        let left = cx.on_release(|this: &mut Self, cx| {
            let typed = this.input.read(cx).value().trim().to_owned();
            if typed != this.shown {
                let _ = (this.enter)(&typed, cx);
            }
        });
        Typing {
            input,
            shown: "".into(),
            enter: Rc::new(|_, _| Ok(String::new())),
            trouble: None,
            _news: [news, left],
        }
    }

    fn write(&self, text: SharedString, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |i, cx| i.set_value(text, window, cx));
    }

    /// Invalid text is reported after Enter, and discarded when the field loses the focus.
    fn apply(&mut self, leaving: bool, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).value().trim().to_owned();
        self.trouble = None;
        if typed != self.shown {
            let enter = self.enter.clone();
            match enter(&typed, cx) {
                Ok(text) => self.write(text.into(), window, cx),
                Err(_) if leaving => self.write(self.shown.clone(), window, cx),
                Err(e) => self.trouble = Some(e.into()),
            }
        }
        cx.notify();
    }
}

#[derive(IntoElement)]
pub struct Combo {
    id: &'static str,
    name: &'static str,
    shown: SharedString,
    choices: Vec<(SharedString, bool)>,
    choose: Choose,
    enter: Enter,
}

/// `say` and `read` convert between a value and its text.
pub fn combo<T: Copy + PartialOrd + 'static>(
    id: &'static str,
    name: &'static str,
    (now, values): (T, &[T]),
    say: impl Fn(T) -> String + 'static,
    read: impl Fn(&str) -> Result<T, String> + 'static,
    set: impl Fn(T, &mut App) + 'static,
) -> AnyElement {
    let values = with(values, now);
    let set = Rc::new(set);
    let choose = set.clone();
    Combo {
        id,
        name,
        shown: say(now).into(),
        choices: values.iter().map(|v| (say(*v).into(), *v == now)).collect(),
        choose: Rc::new(move |i, _, cx| choose(values[i], cx)),
        enter: Rc::new(move |typed, cx| {
            let value = read(typed)?;
            if value != now {
                set(value, cx);
            }
            Ok(say(value))
        }),
    }
    .into_any_element()
}

impl RenderOnce for Combo {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let l = look(cx).clone();
        let state = window.use_keyed_state(ElementId::from((self.id, 0usize)), cx, Typing::new);
        state.update(cx, |t, cx| {
            t.enter = self.enter;
            if t.shown != self.shown {
                t.shown = self.shown.clone();
                t.trouble = None;
                t.write(self.shown.clone(), window, cx);
            }
        });
        let (input, trouble) = {
            let t = state.read(cx);
            (t.input.clone(), t.trouble.clone())
        };
        let on = input.read(cx).focus_handle(cx).is_focused(window);
        let edge = match trouble {
            Some(_) => l.bad,
            None if on => l.key,
            None => l.line,
        };
        let text = Input::new(&input)
            .appearance(false)
            .aria_label(self.name)
            .text_size(px(13.))
            .px(px(0.));
        div()
            .flex()
            .flex_col()
            .items_end()
            .child(
                div()
                    .row()
                    .items_center()
                    .w(px(138.))
                    .h(px(32.))
                    .ps(px(11.))
                    .pe(px(2.))
                    .rounded(l.capsule(8.))
                    .rim(&l)
                    .bg(l.up2)
                    .border_1()
                    .border_color(edge)
                    .child(div().flex_1().min_w_0().child(text))
                    .child(arrow(self.id, self.name, self.shown, self.choices, cx, self.choose)),
            )
            .children(trouble.map(|t| {
                div()
                    .id((self.id, 1usize))
                    .role(Role::Alert)
                    .aria_label(t.clone())
                    .pt(px(4.))
                    .text_color(l.bad)
                    .child(t)
            }))
    }
}

/// Adds the current value to the usual ones.
fn with<T: PartialOrd + Copy>(values: &[T], now: T) -> Vec<T> {
    let mut all = values.to_vec();
    if !all.contains(&now) {
        let at = all.iter().position(|v| *v > now).unwrap_or(all.len());
        all.insert(at, now);
    }
    all
}

const NONE: [&str; 6] = ["", "0", "none", "no limit", "unlimited", "off"];

pub fn speed(typed: &str) -> Result<u32, String> {
    if NONE.contains(&&*typed.to_lowercase()) {
        return Ok(0);
    }
    text::rate(typed).ok_or_else(|| t!("Examples: 2 MB/s, 800 KB/s").into())
}

/// A whole number. `zero` is the name displayed for 0.
pub fn count(range: RangeInclusive<u32>, zero: &'static str) -> impl Fn(&str) -> Result<u32, String> {
    move |typed| {
        let typed = typed.to_lowercase();
        let number = typed.split_whitespace().next().unwrap_or("0");
        let value = if typed == zero.to_lowercase() || NONE.contains(&&*typed) {
            Some(0)
        } else {
            number.parse().ok()
        };
        value
            .filter(|n| range.contains(n))
            .ok_or_else(|| t!("Enter {} to {}", range.start(), range.end()))
    }
}

pub fn ratio(typed: &str) -> Result<f64, String> {
    if NONE.contains(&&*typed.to_lowercase()) {
        return Ok(0.);
    }
    let value = typed.replace(',', ".").parse().ok();
    value
        .filter(|r| (0. ..=1000.).contains(r))
        .ok_or_else(|| t!("Enter 0 to 1000").into())
}

pub fn size(typed: &str) -> Result<u64, String> {
    text::bytes(typed)
        .filter(|s| *s >= 1.)
        .map(|s| s as u64)
        .ok_or_else(|| t!("Examples: 50 MB, 1.5 GB").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_read_as_they_are_displayed() {
        for limit in [0, 512 << 10, 1 << 20, 7 << 20] {
            assert_eq!(speed(&crate::small::limit_name(limit)), Ok(limit));
        }
        assert_eq!(speed("no limit"), Ok(0));
        assert_eq!(speed("3.5"), Ok(3_670_016));
        assert!(speed("fast").is_err());
        let connections = count(0..=32, "Automatic");
        assert_eq!(connections("Automatic"), Ok(0));
        assert_eq!(connections("12"), Ok(12));
        assert_eq!(connections("33"), Err("Enter 0 to 32".into()));
        assert_eq!(count(0..=3650, "Always")("45 days"), Ok(45));
        assert!(count(1..=50, "")("0").is_err());
        assert_eq!((ratio("1,5"), ratio("No limit")), (Ok(1.5), Ok(0.)));
        assert!(ratio("-1").is_err());
        assert_eq!(size("50 MB"), Ok(50 << 20));
        assert_eq!(size("5 GB"), Ok(5 << 30));
        assert_eq!(with(&[1, 5], 3), [1, 3, 5]);
    }
}
