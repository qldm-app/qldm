//! The country of an IP address, with name and flag. Works offline.
//!
//! The data is created by `tools/countries.mjs`: IP ranges of DB-IP (CC BY 4.0), names of the Unicode CLDR, flags of
//! `flag-icons` (MIT).

use std::collections::HashMap;
use std::io::Read;
use std::net::IpAddr;
use std::sync::{LazyLock, Mutex};

use flate2::read::DeflateDecoder;

static RANGES: &[u8] = include_bytes!("../data/ranges.bin");
static NAMES: &[u8] = include_bytes!("../data/names.bin");

/// All flags in one PNG picture, `PER_ROW` in a row. The position of a flag is `Country::index`.
pub static FLAGS: &[u8] = include_bytes!("../data/flags.png");
pub const PER_ROW: usize = 16;
pub const FLAG_WIDTH: usize = 60;
pub const FLAG_HEIGHT: usize = 45;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Country(u8);

static CODES: LazyLock<Vec<String>> = LazyLock::new(|| names(0));

impl Country {
    /// `None` for private addresses and those of no country.
    pub fn of(address: IpAddr) -> Option<Country> {
        static KNOWN: LazyLock<Mutex<HashMap<IpAddr, Option<Country>>>> = LazyLock::new(Mutex::default);
        let mut known = KNOWN.lock().unwrap();
        *known.entry(address).or_insert_with(|| find(address.to_canonical()))
    }

    pub fn from_code(code: &str) -> Option<Country> {
        let at = CODES.iter().position(|c| c == code)?;
        Some(Country(at as u8))
    }

    pub fn index(self) -> usize {
        self.0.into()
    }

    /// Two letters, ISO 3166-1
    pub fn code(self) -> &'static str {
        &CODES[self.index()]
    }

    /// The name in the chosen language
    pub fn name(self) -> String {
        static NOW: Mutex<Option<(&str, Vec<String>)>> = Mutex::new(None);
        let language = qldm_language::language().code;
        let mut now = NOW.lock().unwrap();
        if now.as_ref().is_none_or(|(code, _)| *code != language) {
            let at = qldm_language::ALL.iter().position(|l| l.code == language);
            *now = Some((language, names(1 + at.expect("a known language"))));
        }
        now.as_ref().expect("just read").1[self.index()].clone()
    }
}

fn names(block: usize) -> Vec<String> {
    let end = |block: usize| u32::from_le_bytes(NAMES[block * 4..][..4].try_into().unwrap()) as usize;
    let first = 4 * (1 + qldm_language::ALL.len());
    let start = if block == 0 { first } else { end(block - 1) };
    let text = String::from_utf8(unpacked(&NAMES[start..end(block)])).expect("names in UTF-8");
    text.split('\n').map(String::from).collect()
}

fn unpacked(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    DeflateDecoder::new(bytes).read_to_end(&mut out).expect("packed data");
    out
}

/// Reads all ranges. This takes a few milliseconds, but the unpacked list does not stay in memory.
fn find(address: IpAddr) -> Option<Country> {
    let middle = 4 + u32::from_le_bytes(RANGES[..4].try_into().unwrap()) as usize;
    let (part, wanted) = match address {
        IpAddr::V4(a) => (&RANGES[4..middle], u64::from(a.to_bits())),
        IpAddr::V6(a) => (&RANGES[middle..], (a.to_bits() >> 80) as u64),
    };
    let list = unpacked(part);
    let count = u32::from_le_bytes(list[..4].try_into().unwrap()) as usize;
    let (countries, mut lengths) = list[4..].split_at(count);
    let (mut start, mut found) = (0, 0);
    for country in countries {
        let (mut length, mut shift) = (0, 0);
        while let [byte, rest @ ..] = lengths {
            lengths = rest;
            length |= u64::from(byte & 127) << shift;
            shift += 7;
            if *byte < 128 {
                break;
            }
        }
        start += length;
        if start > wanted {
            break;
        }
        found = *country;
    }
    found.checked_sub(1).map(Country)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(address: &str) -> Option<&'static str> {
        Country::of(address.parse().unwrap()).map(Country::code)
    }

    #[test]
    fn known_addresses() {
        assert_eq!(code("8.8.8.8"), Some("US"));
        assert_eq!(code("193.0.6.139"), Some("NL"), "RIPE");
        assert_eq!(code("2001:67c:2e8:22::c100:68b"), Some("NL"), "RIPE");
        assert_eq!(code("::ffff:193.0.6.139"), Some("NL"), "IPv4 in IPv6");
        for private in ["127.0.0.1", "192.168.1.1", "10.0.0.1", "::1", "fe80::1", "0.0.0.0"] {
            assert_eq!(code(private), None, "{private}");
        }
    }

    #[test]
    fn a_name_in_every_language() {
        for language in qldm_language::ALL {
            qldm_language::choose(Some(language.code));
            let all = CODES.len();
            assert!(
                (0..all).all(|i| !Country(i as u8).name().is_empty()),
                "{}",
                language.code
            );
            assert_eq!(names(1).len(), all);
        }
        let germany = Country::from_code("DE").unwrap();
        for (language, name) in [("en", "Germany"), ("de", "Deutschland"), ("ur", "جرمنی")] {
            qldm_language::choose(Some(language));
            assert_eq!(germany.name(), name);
        }
    }
}
