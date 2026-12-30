//! `t!` and `n!`, the texts of the interface.

use proc_macro::{Delimiter, TokenStream, TokenTree};

/// `t!("Limit {speed}")` or `t!("{} of {}", a, b)`: the text in the chosen language.
///
/// A text without placeholders is a `&'static str`, another one a `String`. A note for texts with several meanings
/// follows a `|`: `t!("Open|state")`.
#[proc_macro]
pub fn t(input: TokenStream) -> TokenStream {
    expand(input, false).unwrap_or_else(failed)
}

/// `n!(count, "1 file", "{n} files")`: the form for this number. `{n}` is the number itself.
#[proc_macro]
pub fn n(input: TokenStream) -> TokenStream {
    expand(input, true).unwrap_or_else(failed)
}

fn failed(why: String) -> TokenStream {
    format!("::core::compile_error!({why:?})")
        .parse()
        .expect("a macro call")
}

fn expand(input: TokenStream, counted: bool) -> Result<TokenStream, String> {
    let mut parts = split(input).into_iter();
    let mut next = |what: &str| parts.next().ok_or(format!("{what} is missing"));
    let number = if counted { Some(next("the number")?) } else { None };
    let one = if counted {
        Some(literal(next("the singular")?)?)
    } else {
        None
    };
    let key = literal(next("the text")?)?;

    let (mut given, mut named) = (Vec::new(), Vec::new());
    for part in parts {
        let tokens: Vec<TokenTree> = part.clone().into_iter().collect();
        match &tokens[..] {
            [TokenTree::Ident(name), TokenTree::Punct(sign), rest @ ..]
                if sign.as_char() == '='
                    && !matches!(rest.first(), Some(TokenTree::Punct(p)) if p.as_char() == '=') =>
            {
                named.push((name.to_string(), rest.iter().cloned().collect::<TokenStream>()));
            }
            _ => given.push(part),
        }
    }

    let text = value(&key)?;
    let mut values = Vec::new();
    let mut position = 0;
    let mut used = 0;
    for hole in holes(&text)? {
        let (name, format) = hole.split_once(':').map_or((hole.as_str(), ""), |(n, f)| (n, f));
        if counted && name == "n" {
            continue;
        }
        let name = if name.is_empty() {
            position += 1;
            (position - 1).to_string()
        } else {
            name.to_owned()
        };
        if values.iter().any(|(n, _)| *n == name) {
            continue;
        }
        let from = if let Ok(at) = name.parse::<usize>() {
            used += 1;
            given.get(at).ok_or(format!("no value for {{{name}}}"))?.to_string()
        } else {
            named
                .iter()
                .find(|(n, _)| *n == name)
                .map_or(name.clone(), |(_, v)| v.to_string())
        };
        let format = if format.is_empty() {
            "{}".into()
        } else {
            format!("{{:{format}}}")
        };
        values.push((name, format!("::std::format!({format:?}, {from})")));
    }
    if used != given.len() {
        return Err(format!("{} values for {used} places", given.len()));
    }
    let values: String = values.iter().map(|(n, v)| format!("({n:?}, {v}),")).collect();
    let code = match (number, one) {
        (Some(number), Some(one)) => {
            format!("::qldm_language::counted(({number}) as u64, {one}, {key}, &[{values}])")
        }
        _ if values.is_empty() => format!("::qldm_language::of({key})"),
        _ => format!("::qldm_language::filled({key}, &[{values}])"),
    };
    code.parse().map_err(|e| format!("{e}: {code}"))
}

fn split(input: TokenStream) -> Vec<TokenStream> {
    let mut parts = vec![TokenStream::new()];
    for token in input {
        match &token {
            TokenTree::Punct(p) if p.as_char() == ',' => parts.push(TokenStream::new()),
            _ => parts.last_mut().expect("a part").extend([token]),
        }
    }
    parts.retain(|p| !p.is_empty());
    parts
}

fn literal(part: TokenStream) -> Result<String, String> {
    let tokens: Vec<TokenTree> = part.into_iter().collect();
    match &tokens[..] {
        [TokenTree::Literal(l)] if l.to_string().starts_with('"') => Ok(l.to_string()),
        [TokenTree::Group(g)] if g.delimiter() == Delimiter::None => literal(g.stream()),
        _ => Err("the text must be a literal".into()),
    }
}

/// The text of a string literal
fn value(literal: &str) -> Result<String, String> {
    let inner = literal
        .strip_prefix('"')
        .and_then(|l| l.strip_suffix('"'))
        .unwrap_or(literal);
    let mut out = String::new();
    let mut signs = inner.chars().peekable();
    while let Some(c) = signs.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match signs.next() {
            Some('n') => out.push('\n'),
            Some(c @ ('"' | '\\' | '\'')) => out.push(c),
            Some('\n' | '\r') => while signs.next_if(|c| c.is_whitespace()).is_some() {},
            other => return Err(format!("\\{} is not supported", other.unwrap_or_default())),
        }
    }
    Ok(out)
}

fn holes(text: &str) -> Result<Vec<String>, String> {
    let mut all = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(['{', '}']) {
        let end = rest[start..].find('}').map(|e| start + e);
        match end {
            Some(end) if rest[start..].starts_with('{') && !rest[start + 1..end].contains('{') => {
                all.push(rest[start + 1..end].to_owned());
                rest = &rest[end + 1..];
            }
            _ => return Err("unbalanced braces".into()),
        }
    }
    Ok(all)
}
