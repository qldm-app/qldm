//! Packs the translations: the keys and the texts of each language in the same order, compressed one by one.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;
use std::{env, fs};

use serde_json::{Map, Value};

fn main() {
    let folder = Path::new("../../languages");
    println!("cargo::rerun-if-changed=../../languages");
    println!("cargo::rerun-if-changed=src/list.rs");
    let list = fs::read_to_string("src/list.rs").expect("list.rs");
    let codes = list
        .split("language(")
        .filter_map(|l| l.trim_start().strip_prefix('"')?.split('"').next());
    let mut translated = vec!["en"];
    let files: Vec<Map<String, Value>> = codes
        .map(|code| match fs::read(folder.join(format!("{code}.json"))) {
            Ok(text) => {
                translated.push(code);
                serde_json::from_slice(&text).unwrap_or_else(|e| panic!("languages/{code}.json: {e}"))
            }
            Err(_) => Map::new(),
        })
        .collect();
    let keys: BTreeSet<&str> = files.iter().flat_map(|f| f.keys().map(String::as_str)).collect();

    let text = |value: Option<&Value>| match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(forms)) => {
            let forms: Vec<&str> = forms.iter().filter_map(Value::as_str).collect();
            forms.join("\x01")
        }
        _ => String::new(),
    };
    let mut parts = vec![keys.iter().copied().collect::<Vec<_>>().join("\0")];
    parts.extend(files.iter().map(|f| {
        let texts: Vec<String> = keys.iter().map(|key| text(f.get(*key))).collect();
        texts.join("\0")
    }));

    let packed = parts.iter().map(|part| {
        let mut out = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        out.write_all(part.as_bytes())
            .and_then(|()| out.finish())
            .expect("compressed texts")
    });
    let packed: Vec<Vec<u8>> = packed.collect();
    let mut at = (packed.len() + 1) * 4;
    let mut out = Vec::new();
    for part in &packed {
        out.extend((at as u32).to_le_bytes());
        at += part.len();
    }
    out.extend((at as u32).to_le_bytes());
    out.extend(packed.concat());
    let target = env::var_os("OUT_DIR").expect("OUT_DIR");
    let target = Path::new(&target);
    fs::write(target.join("languages.bin"), out).expect("languages.bin");
    fs::write(target.join("translated.rs"), format!("&{translated:?}")).expect("translated.rs");
}
