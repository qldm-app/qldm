//! File names from headers and URLs, made valid for Windows.

use std::path::{Path, PathBuf};

/// File name from `Content-Disposition`; `filename*` takes precedence (RFC 6266).
pub fn from_disposition(header: &str) -> Option<String> {
    let mut plain = None;
    let mut extended = None;
    for part in split_params(header) {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "filename*" => {
                let v = value.trim().trim_matches('"');
                let mut it = v.splitn(3, '\'');
                if let (Some(charset), Some(_lang), Some(rest)) = (it.next(), it.next(), it.next()) {
                    let bytes = percent_decode(rest);
                    extended = if charset.eq_ignore_ascii_case("utf-8") {
                        String::from_utf8(bytes).ok()
                    } else {
                        Some(bytes.into_iter().map(char::from).collect())
                    };
                }
            }
            "filename" => plain = Some(unquote(value.trim())),
            _ => {}
        }
    }
    extended.or(plain).filter(|n| !n.trim().is_empty())
}

fn split_params(header: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for c in header.chars() {
        if escaped {
            cur.push(c);
            escaped = false;
            continue;
        }
        match c {
            '\\' if quoted => {
                cur.push(c);
                escaped = true;
            }
            '"' => {
                quoted = !quoted;
                cur.push(c);
            }
            ';' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

fn unquote(v: &str) -> String {
    match v.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Some(inner) => {
            let mut out = String::new();
            let mut esc = false;
            for c in inner.chars() {
                if esc {
                    out.push(c);
                    esc = false;
                } else if c == '\\' {
                    esc = true;
                } else {
                    out.push(c);
                }
            }
            out
        }
        None => v.to_string(),
    }
}

pub fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

pub fn from_url(url: &str) -> Option<String> {
    let no_frag = url.split('#').next().unwrap_or(url);
    let no_query = no_frag.split('?').next().unwrap_or(no_frag);
    let path = no_query
        .split_once("://")
        .map_or(no_query, |(_, rest)| rest.split_once('/').map_or("", |(_, p)| p));
    let last = path.rsplit('/').find(|s| !s.is_empty())?;
    String::from_utf8(percent_decode(last))
        .ok()
        .filter(|n| !n.trim().is_empty())
}

/// Linux limits names to 255 bytes, Windows to 255 UTF-16 units.
fn length(name: &str) -> usize {
    if cfg!(windows) {
        name.chars().count()
    } else {
        name.len()
    }
}

/// Replaces characters and names that Windows does not allow. Linux uses the same names, because files are often moved
/// to drives and systems with these limits.
pub fn safe(name: &str) -> String {
    let mut s: String = name
        .chars()
        .filter(|c| !reorders_text(*c))
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = s.trim().trim_end_matches(['.', ' ']).to_string();
    s = trimmed;
    if length(&s) > 200 {
        let (stem, ext) = split_ext(&s);
        let (mut kept, mut room) = (String::new(), 200usize.saturating_sub(length(ext)));
        for c in stem.chars() {
            let size = length(c.encode_utf8(&mut [0; 4]));
            if size > room {
                break;
            }
            room -= size;
            kept.push(c);
        }
        s = kept + ext;
    }
    let stem = s.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if device {
        s.insert(0, '_');
    }
    if s.is_empty() { "download".to_string() } else { s }
}

/// Unicode bidirectional controls can disguise the file extension.
fn reorders_text(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// The name itself, then `name (1)`, `name (2)` and so on.
pub fn candidates(dir: &Path, name: &str) -> impl Iterator<Item = PathBuf> {
    let (stem, ext) = split_ext(name);
    std::iter::once(dir.join(name)).chain((2..).map(move |n| dir.join(format!("{stem} ({n}){ext}"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_servers_name_wins_and_its_utf8_form_over_the_plain_one() {
        assert_eq!(
            from_disposition(r#"attachment; filename="report 2026.pdf""#).as_deref(),
            Some("report 2026.pdf")
        );
        assert_eq!(
            from_disposition("attachment; filename=plain.zip").as_deref(),
            Some("plain.zip")
        );
        assert_eq!(
            from_disposition(r#"attachment; filename="fallback.txt"; filename*=UTF-8''%C3%B6zet%20d%C3%BC.txt"#)
                .as_deref(),
            Some("özet dü.txt")
        );
        assert_eq!(
            from_disposition(r#"attachment; filename="a;b.txt""#).as_deref(),
            Some("a;b.txt"),
            "a semicolon inside quotes"
        );
        assert_eq!(
            from_disposition(r#"attachment; filename="say \"hi\".txt""#).as_deref(),
            Some(r#"say "hi".txt"#)
        );
        assert_eq!(from_disposition("inline"), None);
    }

    #[test]
    fn the_urls_last_part_decoded() {
        assert_eq!(
            from_url("https://example.com/files/b%20c.zip?token=1#x").as_deref(),
            Some("b c.zip")
        );
        assert_eq!(from_url("https://example.com/dir/").as_deref(), Some("dir"));
        assert_eq!(from_url("https://example.com/"), None);
        assert_eq!(from_url("https://example.com"), None);
    }

    #[test]
    fn a_name_windows_takes() {
        assert_eq!(safe(r#"a<b>c:d"e/f\g|h?i*.txt"#), "a_b_c_d_e_f_g_h_i_.txt");
        assert_eq!(safe("name. . "), "name");
        assert_eq!(safe("CON.txt"), "_CON.txt");
        assert_eq!(safe("com1"), "_com1");
        assert_eq!(safe("nul.tar.gz"), "_nul.tar.gz");
        assert_eq!(
            safe("invoice\u{202e}fdp.exe"),
            "invoicefdp.exe",
            "the real extension stays visible"
        );
        assert_eq!(safe("..\\..\\evil.exe"), ".._.._evil.exe");
        assert_eq!(safe("COMPUTER.txt"), "COMPUTER.txt");
        assert_eq!(safe("   "), "download");
        let long = "x".repeat(300) + ".iso";
        let s = safe(&long);
        assert_eq!(s.chars().count(), 200);
        assert!(s.ends_with(".iso"));
    }

    #[test]
    fn a_taken_name_gets_a_number_before_its_extension() {
        let first = |name: &str| candidates(Path::new("d"), name).take(3).collect::<Vec<_>>();
        assert_eq!(
            first("a.zip"),
            ["a.zip", "a (2).zip", "a (3).zip"].map(|n| Path::new("d").join(n))
        );
        assert_eq!(first("noext")[1], Path::new("d").join("noext (2)"));
    }
}
