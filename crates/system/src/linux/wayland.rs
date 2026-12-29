//! What the desktop offers to windows on Wayland.

use std::sync::OnceLock;

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::{
    Capability, Event, ExtBackgroundEffectManagerV1,
};

#[derive(Clone, Copy, Default)]
pub struct Offers {
    /// It blurs what is behind a window.
    pub blur: bool,
    /// Windows can be put at an edge of the screen.
    pub edges: bool,
}

pub fn offers() -> Offers {
    static OFFERS: OnceLock<Offers> = OnceLock::new();
    *OFFERS.get_or_init(|| ask().unwrap_or_default())
}

fn ask() -> Option<Offers> {
    // An inherited connection can only be used once, which is up to the windows.
    if !crate::places::is_wayland() || std::env::var_os("WAYLAND_SOCKET").is_some() {
        return None;
    }
    let connection = Connection::connect_to_env().ok()?;
    let (globals, mut queue) = registry_queue_init::<Offers>(&connection).ok()?;
    let has = |name: &str| {
        globals
            .contents()
            .with_list(|list| list.iter().any(|g| g.interface == name))
    };
    let mut offers = Offers {
        blur: has("org_kde_kwin_blur_manager"),
        edges: has("zwlr_layer_shell_v1"),
    };
    // If there are both, GPUI uses this one.
    if globals
        .bind::<ExtBackgroundEffectManagerV1, _, _>(&queue.handle(), 1..=1, ())
        .is_ok()
    {
        offers.blur = false;
        queue.roundtrip(&mut offers).ok()?;
    }
    Some(offers)
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for Offers {
    fn event(
        offers: &mut Self,
        _: &ExtBackgroundEffectManagerV1,
        event: Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Event::Capabilities {
            flags: WEnum::Value(flags),
        } = event
        {
            offers.blur = flags.contains(Capability::Blur);
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Offers {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
