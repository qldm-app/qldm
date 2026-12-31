//! Thumbnails: smaller copies of pictures, and for other files those of Quick Look.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::pictures::small;
pub use crate::pictures::{Preview, decoded};

pub fn preview(file: &Path, width: u32, height: u32) -> Option<Preview> {
    small(file, width, height).or_else(|| quick_look(file, width, height))
}

/// Quick Look writes a picture into a folder. It is ended if a file takes it too long.
fn quick_look(file: &Path, width: u32, height: u32) -> Option<Preview> {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let name = format!("qldm-preview-{}-{}", std::process::id(), NUMBER.fetch_add(1, Relaxed));
    let folder = std::env::temp_dir().join(name);
    std::fs::create_dir(&folder).ok()?;
    let mut child = Command::new("/usr/bin/qlmanage")
        .args(["-t", "-s", &width.max(height).to_string(), "-o"])
        .args([&folder, file])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok();
    let began = Instant::now();
    while let Some(running) = &mut child
        && let Ok(None) = running.try_wait()
    {
        if began.elapsed() > Duration::from_secs(10) {
            let _ = running.kill();
            let _ = running.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let made = std::fs::read_dir(&folder).ok().and_then(|mut f| f.next()?.ok());
    let picture = made.and_then(|f| small(&f.path(), width, height));
    let _ = std::fs::remove_dir_all(&folder);
    picture
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_has_a_preview() {
        let icon = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../desktop/assets/icon.png"));
        let p = preview(icon, 64, 64).unwrap();
        assert_eq!((p.width, p.height, p.points.len()), (64, 64, 64 * 64 * 4));
        assert!(preview(Path::new("/not there.png"), 64, 64).is_none());
    }
}
