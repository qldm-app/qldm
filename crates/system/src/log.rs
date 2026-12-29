//! Log files of the desktop programs, including panics.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

const MOST: u64 = 1 << 18;

static PROGRAM: OnceLock<&str> = OnceLock::new();

pub fn begin(program: &'static str) {
    let _ = PROGRAM.set(program);
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        note(&format!("internal error: {info}"));
        usual(info);
    }));
}

pub fn note(text: &str) {
    eprintln!("{text}");
    if let (Some(program), Ok(folder)) = (PROGRAM.get(), qldm_ipc::data_dir()) {
        add(&folder.join("windows.log"), program, text);
    }
}

fn add(file: &Path, program: &str, text: &str) {
    if std::fs::metadata(file).is_ok_and(|m| m.len() > MOST) {
        let _ = std::fs::rename(file, file.with_extension("old.log"));
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let text = text.replace(['\r', '\n'], " ");
    let line = format!("{}.{:03} {program}: {text}\n", now.as_secs(), now.subsec_millis());
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(file) {
        let _ = f.write_all(line.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_entry_is_one_line_and_the_file_stays_small() {
        let dir = std::env::temp_dir().join(format!("qldm-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("windows.log");
        add(&file, "p 1", "first\r\nline");
        add(&file, "p 1", "second");
        let text = std::fs::read_to_string(&file).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert!(lines.len() == 2 && lines[0].ends_with(" p 1: first  line"), "{text}");
        add(&file, "p 1", &"x".repeat(MOST as usize));
        add(&file, "p 1", "after");
        assert!(std::fs::metadata(&file).unwrap().len() < 100);
        assert!(dir.join("windows.old.log").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
