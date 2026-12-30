//! Control from other devices.

use gpui::{Bounds, canvas, fill, point, size};
use qldm_ipc::REMOTE_PORT;
use qrcodegen::{QrCode, QrCodeEcc};

use super::*;

/// The addresses of this computer that other devices can reach, the most likely one first.
fn reachable(adapters: &[Adapter]) -> Vec<(String, String)> {
    let rank = |a: &Adapter| {
        let ip: std::net::Ipv4Addr = a.address.parse().ok()?;
        let name = a.name.to_lowercase();
        let is_virtual = [
            "vethernet",
            "wsl",
            "virtual",
            "vmware",
            "docker",
            "vpn",
            "tun",
            "tap",
            "veth",
            "br-",
        ];
        let is_virtual = is_virtual.iter().any(|v| name.contains(v));
        (ip.is_private()).then_some((is_virtual, ip.octets()[0] != 192, ip))
    };
    let mut all: Vec<_> = adapters.iter().filter_map(|a| Some((rank(a)?, a))).collect();
    all.sort_by_key(|(rank, _)| *rank);
    all.into_iter()
        .map(|(_, a)| (a.name.clone(), a.address.clone()))
        .collect()
}

/// A QR code, black on white in every theme, because some cameras cannot read others.
fn code(text: &str, module: f32) -> Option<impl IntoElement + use<>> {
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

impl SettingsPage {
    pub(super) fn devices(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
        let chosen = self.address.as_ref().filter(|a| addresses.iter().any(|(_, b)| b == *a));
        let chosen = chosen.or(addresses.first().map(|(_, a)| a)).cloned();
        let Some(address) = chosen.filter(|_| !s.remote_key.is_empty()) else {
            all.push(words(t!("This computer is not connected to a local network."), cx));
            return all;
        };
        let shown = format!("http://{address}:{}", s.remote_port);
        let link = format!("{shown}/#{}", s.remote_key);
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
                t!("Scan the code with its camera, or open the link in its browser."),
            ))
            .when(cfg!(windows), |d| {
                d.child(step("3", t!("If Windows asks, allow access for private networks.")))
            })
            .child(
                div()
                    .row()
                    .items_center()
                    .gap(px(12.))
                    .pt(px(4.))
                    .child(copy)
                    .child(div().text_color(l.dim).child(shown)),
            )
            .child(div().text_color(l.dim).says(t!(
                "The connection is not encrypted. Use it only in networks that you trust."
            )));
        all.push(
            div()
                .row()
                .items_center()
                .gap(px(24.))
                .max_w(px(WIDE))
                .px(px(16.))
                .py(px(14.))
                .border_t_1()
                .border_color(l.line)
                .children(code(&link, 5.))
                .child(steps)
                .into_any_element(),
        );
        if addresses.len() > 1 {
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
        let set = self.set("remote_key");
        let renew = Button::new("remote-key", t!("Disconnect all"))
            .height(30.)
            .on_click(move |_, _, cx| set("".into(), cx));
        all.push(line(
            t!("Connected devices"),
            t!("Creates a new code. Every device has to scan it again."),
            renew,
            cx,
        ));
        all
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
    }
}
