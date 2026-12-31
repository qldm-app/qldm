//! Progress on the icon in the Dock.

use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use objc2_foundation::NSString;

pub fn progress(percent: Option<u64>) {
    let Some(main) = MainThreadMarker::new() else { return };
    let text = percent.map(|p| NSString::from_str(&format!("{} %", p.min(100))));
    NSApplication::sharedApplication(main)
        .dockTile()
        .setBadgeLabel(text.as_deref());
}
