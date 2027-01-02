//! Control from other devices.

use gpui::{Bounds, canvas, fill, point, size};
use qldm_ipc::REMOTE_PORT;
use qrcodegen::{QrCode, QrCodeEcc};

use qldm_ipc::reachable;

use super::*;

/// A QR code, black on white in every theme, because some cameras cannot read others.
pub fn code(text: &str, module: f32) -> Option<impl IntoElement + use<>> {
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let count = code.size();
    // The standard requires a margin of four modules.
    let side = px((count + 8) as f32 * module);
    let paint = move |bounds: Bounds<gpui::Pixels>, _, window: &mut Window, _: &mut App| {
        window.paint_quad(fill(bounds, gpui::white()).corner_radii(px(10.)));
        for y in 0..count {
            let mut x = 0;
            while x < count {
                let run = (x..count).take_while(|x| code.get_module(*x, y)).count() as i32;
                if run > 0 {
                    let at = |n: i32| px((n + 4) as f32 * module);
                    let from = bounds.origin + point(at(x), at(y));
                    // Overlaps the next row, so that there are no lines between them on scaled screens.
                    let area = size(px(run as f32 * module), px(module + 0.3));
                    window.paint_quad(fill(Bounds::new(from, area), gpui::black()));
                }
                x += run.max(1);
            }
        }
    };
    Some(
        div()
            .id("qr")
            .role(Role::Image)
            .aria_label(t!("QR code"))
            .flex_none()
            .size(side)
            .child(canvas(|_, _, _| (), paint).size_full()),
    )
}

/// Another device. Those that only help with downloads are not in the list of the devices that can control this one.
#[derive(Clone, Copy, PartialEq)]
pub enum Known {
    Device(i64),
    Partner(i64),
}

impl Known {
    fn number(self) -> usize {
        // The numbers of both lists overlap.
        match self {
            Known::Device(id) => id as usize * 2,
            Known::Partner(id) => id as usize * 2 + 1,
        }
    }
}

impl SettingsPage {
    pub(super) fn ask_for_devices(&self, cx: &mut Context<Self>) {
        let answer = self.store.read(cx).call(Request::Partners, cx);
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            if let Ok(Reply::Partners(all)) = answer.await {
                let _ = this.update(cx, |this: &mut Self, cx| {
                    this.partners = all;
                    cx.notify();
                });
            }
        })
        .detach();
        let answer = self.store.read(cx).call(Request::Devices, cx);
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let answer = answer.await;
            let _ = this.update(cx, |this: &mut Self, cx| match answer {
                Ok(Reply::Devices(all)) if this.devices != all => {
                    this.devices = all;
                    cx.notify();
                }
                Err(e) => this.store.update(cx, |s, cx| s.say(e, None, cx)),
                _ => {}
            });
        })
        .detach();
    }

    /// Removes a device, or all of them.
    fn disconnect(&self, which: Option<Known>, cx: &mut Context<Self>) {
        let request = match which {
            None => Request::Disconnect { id: None },
            Some(Known::Device(id)) => Request::Disconnect { id: Some(id) },
            Some(Known::Partner(id)) => Request::ForgetPartner { id },
        };
        self.store.update(cx, |s, cx| s.tell(request, cx));
        self.ask_for_devices(cx);
    }

    fn rename(&mut self, which: Known, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name.to_owned()));
        input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        let typed = cx.subscribe(&input, |this: &mut Self, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.renamed(cx);
            }
        });
        self.renaming = Some((which, input, typed));
        cx.notify();
    }

    fn renamed(&mut self, cx: &mut Context<Self>) {
        let Some((which, input, _)) = self.renaming.take() else {
            return;
        };
        let name = input.read(cx).value().trim().to_owned();
        if !name.is_empty() {
            let request = match which {
                Known::Device(id) => Request::RenameDevice { id, name },
                Known::Partner(id) => Request::RenamePartner { id, name },
            };
            self.store.update(cx, |s, cx| s.tell(request, cx));
            self.ask_for_devices(cx);
        }
        cx.notify();
    }

    /// The QR code with the address. It gives no access.
    fn invitation(&self, address: &str, port: u16, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let link = format!("http://{address}:{port}");
        let copy = link.clone();
        let to = self.store.clone();
        let copy = Button::new("copy-remote", t!("Copy link")).on_click(move |_, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.clone()));
            to.update(cx, |s, cx| s.say(t!("Link copied."), None, cx));
        });
        let step = |n: &'static str, text: &'static str| {
            div()
                .row()
                .gap(px(10.))
                .child(div().flex_none().strong().child(n))
                .child(div().flex_1().min_w_0().says(text))
        };
        let steps = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(step(
                "1",
                t!("Connect the device to the same network as this computer."),
            ))
            .child(step(
                "2",
                t!("Scan the code with the QLDM app or the camera, or open the address in the browser."),
            ))
            .child(step(
                "3",
                t!("Select Connect on the device, and enter the PIN that this computer then shows."),
            ))
            .when(cfg!(windows), |d| {
                d.child(step("4", t!("If Windows asks, allow access for private networks.")))
            })
            .child(
                div()
                    .row()
                    .items_center()
                    .gap(px(18.))
                    .pt(px(4.))
                    .child(copy)
                    .child(div().min_w_0().says(link.clone())),
            )
            .child(div().text_color(l.dim).says(t!(
                "The code contains only the address. Without a PIN, a device sees nothing."
            )));
        div()
            .row()
            .items_center()
            .gap(px(24.))
            .max_w(px(WIDE))
            .px(px(16.))
            .py(px(14.))
            .border_t_1()
            .border_color(l.line)
            .children(code(&link, 6.))
            .child(steps)
            .into_any_element()
    }

    pub(super) fn devices(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let l = look(cx).clone();
        let store = self.store.read(cx);
        let s = store.state.settings.clone();
        let error = store.state.remote_error.clone();
        let title = t!("Control from other devices");
        let set = self.set("remote");
        let mut all = vec![line(
            title,
            t!("Phones, tablets and computers in the same network can add, control and play downloads in the browser."),
            switch("remote", title, s.remote, cx, move |on, _, cx| set(on.into(), cx)),
            cx,
        )];
        if !s.remote {
            all.extend(self.known(window, cx));
            return all;
        }
        if let Some(why) = error {
            let why = t!("Other devices cannot connect: {why}.");
            all.push(
                div()
                    .px(px(16.))
                    .pb(px(12.))
                    .text_color(l.bad)
                    .says(why)
                    .into_any_element(),
            );
        }
        let addresses = reachable(&self.adapters);
        all.push(match self.chosen_address(&addresses) {
            None => words(t!("This computer is not connected to a local network."), cx),
            Some(address) => self.invitation(&address, s.remote_port, cx),
        });
        all.extend(self.known(window, cx));
        all.push(group(t!("Connection"), cx));
        if let Some(address) = self.chosen_address(&addresses).filter(|_| addresses.len() > 1) {
            let choices = addresses.iter();
            let choices = choices.map(|(name, a)| (format!("{} ({a})", text::shown(name)).into(), *a == address));
            let this = cx.entity();
            let name = t!("Address");
            all.push(line(
                name,
                t!("Choose the network adapter that the other device can reach."),
                pick(
                    "remote-address",
                    name,
                    address.clone(),
                    choices.collect(),
                    cx,
                    move |i, _, cx| {
                        this.update(cx, |this, cx| {
                            this.address = Some(addresses[i].1.clone());
                            cx.notify();
                        })
                    },
                ),
                cx,
            ));
        }
        all.push(self.number(
            "remote_port",
            t!("Port"),
            t!("Change it if another program uses it."),
            (u32::from(s.remote_port), &[u32::from(REMOTE_PORT), 8080, 9000]),
            (|n| n.to_string(), count(1024..=65535, "8130")),
            cx,
        ));
        all.push(words(
            t!("The connection is not encrypted. Use it only in networks that you trust."),
            cx,
        ));
        all
    }

    /// Each known device once, with what it is used for
    fn known(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = text::now();
        let with = t!("Cooperative download");
        let devices = self.devices.iter().map(|d| {
            let partner = self.partners.iter().find(|p| p.device == Some(d.id));
            let used = t!("Last used: {}", text::when(d.seen_at, now));
            let about = match partner {
                Some(p) if p.online => text::list([t!("Can control this device"), with, t!("Connected")]),
                Some(_) => text::list([t!("Can control this device"), with, &used]),
                None => text::list([t!("Can control this device"), &used]),
            };
            (Known::Device(d.id), d.name.clone(), about)
        });
        let partners = self.partners.iter().filter(|p| p.device.is_none()).map(|p| {
            let used = match p.online {
                true => t!("Connected").to_owned(),
                false => t!("Last used: {}", text::when(p.seen_at, now)),
            };
            (Known::Partner(p.id), p.name.clone(), text::list([with, &used]))
        });
        let known: Vec<_> = devices.chain(partners).collect();
        let mut all = vec![group(t!("Known devices"), cx)];
        if known.is_empty() {
            all.push(words(t!("No devices are connected."), cx));
        }
        let count = known.len();
        for (which, old, about) in known {
            let name = match old.is_empty() {
                true => t!("Unknown device").to_owned(),
                false => text::shown(&old),
            };
            let end = match self.renaming.as_ref().filter(|(r, ..)| *r == which) {
                Some((_, input, _)) => div().w(px(260.)).child(field(t!("Name"), input, window, cx)),
                None => div()
                    .row()
                    .gap(px(8.))
                    .child(
                        Button::icon_only(("rename-device", which.number()), "edit", t!("Rename"))
                            .about(&name)
                            .height(30.)
                            .on_click(cx.listener(move |this, _, window, cx| this.rename(which, &old, window, cx))),
                    )
                    .child(
                        Button::new(("remove-device", which.number()), t!("Remove"))
                            .about(&name)
                            .height(30.)
                            .on_click(cx.listener(move |this, _, _, cx| this.disconnect(Some(which), cx))),
                    ),
            };
            all.push(line(name, about, end, cx));
        }
        if count > 1 {
            let end = Button::new("remove-devices", t!("Remove all"))
                .height(30.)
                .on_click(cx.listener(|this, _, _, cx| this.disconnect(None, cx)));
            all.push(line(
                t!("Remove all"),
                t!("The devices have to be connected again."),
                end,
                cx,
            ));
        }
        all
    }

    fn chosen_address(&self, all: &[(String, String)]) -> Option<String> {
        let chosen = self.address.as_ref().filter(|a| all.iter().any(|(_, b)| b == *a));
        chosen.or(all.first().map(|(_, a)| a)).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_of_the_local_network_comes_first() {
        let adapter = |name: &str, address: &str| Adapter {
            vpn: false,
            name: name.into(),
            address: address.into(),
        };
        let all = [
            adapter("vEthernet (WSL)", "172.28.0.1"),
            adapter("Ethernet", "10.1.2.3"),
            adapter("Internet", "93.184.216.34"),
            adapter("Wi-Fi", "192.168.1.20"),
            adapter("Wi-Fi", "fe80::1"),
        ];
        let found: Vec<String> = reachable(&all).into_iter().map(|(_, a)| a).collect();
        assert_eq!(found, ["192.168.1.20", "10.1.2.3", "172.28.0.1"]);
        // Some networks give public addresses to all devices.
        let found: Vec<String> = reachable(&[all[0].clone(), all[2].clone()])
            .into_iter()
            .map(|(_, a)| a)
            .collect();
        assert_eq!(found, ["93.184.216.34", "172.28.0.1"]);
    }
}
