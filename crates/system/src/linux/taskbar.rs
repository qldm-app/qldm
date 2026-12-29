//! Progress on the icon in the dock, for desktops that show it (Ubuntu Dock, KDE Plasma and others).

use std::collections::HashMap;

use zbus::Variant;

pub fn progress(percent: Option<u64>) {
    std::thread::spawn(move || {
        let _: zbus::Result<()> = pollster::block_on(async {
            let part = percent.unwrap_or(0).min(100) as f64 / 100.0;
            let about = HashMap::from([
                ("progress", Variant::from(part)),
                ("progress-visible", Variant::from(percent.is_some())),
            ]);
            // Docks forget the progress when the connection ends.
            static BUS: std::sync::OnceLock<zbus::Connection> = std::sync::OnceLock::new();
            let bus = match BUS.get() {
                Some(bus) => bus,
                None => {
                    let made = zbus::Connection::session().await?;
                    BUS.get_or_init(|| made)
                }
            };
            let body = ("application://qldm.desktop", about);
            let interface = "com.canonical.Unity.LauncherEntry";
            bus.emit_signal(None::<&str>, "/qldm", interface, "Update", &body).await
        });
    });
}
