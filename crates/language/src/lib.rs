//! The texts of the interface in all languages.
//!
//! The English text in the source code is the key. The translations are in the folder `languages`, a file for each
//! language; `node tools/languages.mjs` updates them. `build.rs` packs them into the program.

extern crate self as qldm_language;

mod list;
mod plural;

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Mutex, RwLock};

pub use list::{ALL, Language};
pub use plural::Plural;
pub use qldm_language_macro::{n, t};

static PACK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/languages.bin"));

struct Loaded {
    language: &'static Language,
    texts: HashMap<&'static str, Vec<&'static str>>,
}

static CURRENT: RwLock<Option<&'static Loaded>> = RwLock::new(None);
static KNOWN: Mutex<Vec<&'static Loaded>> = Mutex::new(Vec::new());

fn english() -> &'static Language {
    ALL.iter().find(|l| l.code == "en").expect("English")
}

/// The parts of the pack: the keys, then the texts of each language in the order of `ALL`
fn part(index: usize) -> &'static str {
    let number = |at: usize| u32::from_le_bytes(PACK[at..at + 4].try_into().expect("four bytes")) as usize;
    let (from, to) = (number(index * 4), number(index * 4 + 4));
    let mut text = String::new();
    let read = flate2::read::DeflateDecoder::new(&PACK[from..to]).read_to_string(&mut text);
    read.expect("texts of the pack");
    text.leak()
}

fn load(language: &'static Language) -> &'static Loaded {
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(loaded) = known.iter().find(|l| l.language.code == language.code) {
        return loaded;
    }
    let index = ALL.iter().position(|l| l.code == language.code).unwrap_or_default();
    let (keys, texts) = (part(0).split('\0'), part(index + 1).split('\0'));
    let texts = keys.zip(texts).filter(|(_, text)| !text.is_empty());
    let texts = texts.map(|(key, text)| {
        let forms = text.split('\x01');
        let forms = forms.map(|form| if language.is_rtl() { &*marked(form).leak() } else { form });
        (key, forms.collect())
    });
    let texts = texts.collect();
    let loaded: &'static Loaded = Box::leak(Box::new(Loaded { language, texts }));
    known.push(loaded);
    loaded
}

/// Chooses the language with this code, or the language of the system.
pub fn choose(code: Option<&str>) {
    let language = code
        .and_then(|code| ALL.iter().find(|l| l.code == code && l.is_translated()))
        .unwrap_or_else(of_system);
    let loaded = (language.code != "en").then(|| load(language));
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = loaded;
}

/// The first language of the system that QLDM has
pub fn of_system() -> &'static Language {
    sys_locale::get_locales()
        .find_map(|l| Language::for_locale(&l)?.or_variant())
        .unwrap_or_else(english)
}

fn current() -> Option<&'static Loaded> {
    *CURRENT.read().unwrap_or_else(|e| e.into_inner())
}

pub fn language() -> &'static Language {
    current().map_or_else(english, |l| l.language)
}

/// Whether the interface runs from right to left
pub fn is_rtl() -> bool {
    language().is_rtl()
}

/// Leaves out the note after the `|`.
fn plain(key: &str) -> &str {
    key.split_once('|').map_or(key, |(text, _)| text)
}

pub fn of(key: &'static str) -> &'static str {
    let found = current().and_then(|l| l.texts.get(key)).and_then(|forms| forms.first());
    found.copied().unwrap_or_else(|| plain(key))
}

pub fn filled(key: &'static str, values: &[(&str, String)]) -> String {
    fill(of(key), values)
}

pub fn counted(n: u64, one: &'static str, key: &'static str, values: &[(&str, String)]) -> String {
    let loaded = current().and_then(|l| Some((l.language, l.texts.get(key)?)));
    let form = match loaded {
        Some((language, forms)) => forms.get(language.plural.form(n)).or(forms.last()).copied(),
        None => None,
    };
    let form = form.unwrap_or(plain(if n == 1 { one } else { key }));
    let mut all = vec![("n", number(n))];
    all.extend(values.iter().cloned());
    fill(form, &all)
}

/// A number with thousands separators
pub fn number(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Whether the letter belongs to a script from right to left
pub fn is_from_right(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}

/// Marks a text from right to left, because GPUI draws every line as one from left to right. Spaces remain outside,
/// so that joined texts are separated. DirectWrite does not know the newer isolating marks.
fn marked(text: &str) -> String {
    let inner = text.trim();
    let (before, after) = text.split_at(text.len() - text.trim_start().len());
    let after = &after[inner.len()..];
    format!("{before}\u{202b}{inner}\u{202c}{after}")
}

fn fill(text: &str, values: &[(&str, String)]) -> String {
    let (mut out, mut rest, mut position) = (String::new(), text, 0);
    while let Some((before, after)) = rest.split_once('{') {
        let Some((hole, after)) = after.split_once('}') else {
            break;
        };
        out.push_str(before);
        let name = hole.split(':').next().unwrap_or_default();
        let name = if name.is_empty() {
            position += 1;
            (position - 1).to_string()
        } else {
            name.to_owned()
        };
        if let Some((_, value)) = values.iter().find(|(n, _)| *n == name) {
            // A value with another direction does not change the order of the words around it.
            match text.contains('\u{202b}') {
                true if value.starts_with('\u{202b}')
                    || value.chars().find(|c| c.is_alphabetic()).is_some_and(is_from_right) =>
                {
                    out.push_str(value)
                }
                true => out.extend(["\u{202a}", value, "\u{202c}"]),
                false => out.push_str(value),
            }
        }
        rest = after;
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_filled_and_counted() {
        let (speed, share) = ("2 MB/s", 41.6);
        assert_eq!(t!("Pause"), "Pause");
        assert_eq!(t!("Open|state"), "Open");
        assert_eq!(t!("Limit {speed}"), "Limit 2 MB/s");
        assert_eq!(t!("{:.0} % of {}", share, "x"), "42 % of x");
        assert_eq!(t!("{a} {b}", b = 1 + 1, a = "{b}"), "{b} 2");
        assert_eq!(t!("“{}” \"a\"\n", speed,), "“2 MB/s” \"a\"\n");
        assert_eq!(n!(1, "1 file", "{n} files"), "1 file");
        assert_eq!(n!(12_345, "1 file", "{n} files"), "12,345 files");
        assert_eq!(n!(2, "1 file in {speed}", "{n} files in {speed}"), "2 files in 2 MB/s");
        assert_eq!(fill("{1} von {}", &[("0", "a".into()), ("1", "b".into())]), "b von a");
    }

    #[test]
    fn the_locale_of_the_system_selects_the_language() {
        for (locale, code) in [
            ("en-US", "en"),
            ("de_AT.UTF-8", "de"),
            ("ur-PK", "ur"),
            ("pt-BR", "pt-BR"),
            ("pt_PT@euro", "pt-PT"),
            ("es-ES", "es"),
            ("es-MX", "es-419"),
            ("zh-TW", "zh-Hant"),
            ("zh-Hans-HK", "zh-Hans"),
            ("zh-CN", "zh-Hans"),
            ("sr-Latn-RS", "sr-Latn"),
            ("sr-Cyrl-RS", "sr"),
            ("no", "nb"),
            ("fil-PH", "fil"),
        ] {
            assert_eq!(Language::for_locale(locale).map(|l| l.code), Some(code), "{locale}");
        }
        assert!(Language::for_locale("C").is_none());
        let used = |locale: &str| Language::for_locale(locale)?.or_variant().map(|l| l.code);
        assert_eq!((used("de-CH"), used("pt-PT")), (Some("de"), Some("pt-BR")));
        assert_eq!(used("xh-ZA"), None);
    }

    #[test]
    fn texts_from_right_to_left_are_marked() {
        assert_eq!(marked(" {n} \u{627}"), " \u{202b}{n} \u{627}\u{202c}");
        let filled = fill(
            "\u{202b}{} \u{627} {}\u{202c}",
            &[("0", "5 MB".into()), ("1", "\u{628}".into())],
        );
        assert_eq!(filled, "\u{202b}\u{202a}5 MB\u{202c} \u{627} \u{628}\u{202c}");
    }

    #[test]
    fn every_language_can_be_loaded() {
        assert!(
            ALL.windows(2)
                .all(|w| w[0].code < w[1].code || w[0].code.starts_with("es"))
        );
        for language in ALL {
            let loaded = load(language);
            let forms = language.plural.examples().len();
            for (key, texts) in &loaded.texts {
                assert!(texts.len() == 1 || texts.len() == forms, "{}: {key}", language.code);
            }
        }
    }
}
