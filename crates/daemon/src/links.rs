//! Finds the links on a web page.

use std::collections::HashSet;

use qldm_ipc::Link;
use url::Url;

const MOST: usize = 5000;

pub fn find(page: &str, address: &Url) -> Vec<Link> {
    let mut base = address.clone();
    let mut found: Vec<Link> = Vec::new();
    let mut seen = HashSet::new();
    let mut open: Option<usize> = None;
    let mut rest = page;
    while let Some(at) = rest.find('<') {
        if let Some(link) = open.and_then(|i| found.get_mut(i)) {
            link.text += &rest[..at];
        }
        rest = &rest[at + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            rest = comment.split_once("-->").map_or("", |(_, after)| after);
            continue;
        }
        let end = tag_end(rest);
        let tag = &rest[..end];
        rest = rest.get(end + 1..).unwrap_or("");
        let name: String = tag
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '/')
            .collect();
        let name = name.trim_end_matches('/').to_ascii_lowercase();
        let source = match name.as_str() {
            "/a" => {
                open = None;
                continue;
            }
            // Their content is not text of the page.
            "script" | "style" => {
                let close = format!("</{name}");
                rest = rest.find(&close).map_or("", |at| &rest[at..]);
                continue;
            }
            "a" | "area" | "base" => attribute(tag, "href"),
            "img" | "video" | "audio" | "source" | "embed" => attribute(tag, "src"),
            _ => None,
        };
        let largest = attribute(tag, "srcset").and_then(|s| largest(&decoded(&s)));
        let source = largest.or(source);
        let Some(link) = source.and_then(|s| base.join(decoded(&s).trim()).ok()) else {
            continue;
        };
        if name == "base" {
            base = link;
            continue;
        }
        if !matches!(link.scheme(), "http" | "https" | "magnet" | "ftp") {
            continue;
        }
        // The link leads to the large version of this preview.
        if let Some(i) = open.filter(|i| name == "img" && is_picture(&found[*i].url)) {
            found[i].text += &attribute(tag, "alt").unwrap_or_default();
            continue;
        }
        let mut url = link;
        if url.scheme() != "magnet" {
            url.set_fragment(None);
        }
        let picture = name == "img" || attribute(tag, "srcset").is_some();
        if picture && seen.contains(&url) {
            let known = found.iter_mut().find(|l| l.url == url.as_str());
            known.into_iter().for_each(|l| l.picture = true);
        }
        if url != *address && seen.insert(url.clone()) && found.len() < MOST {
            let text = attribute(tag, "alt").unwrap_or_default();
            found.push(Link {
                url: url.into(),
                text,
                picture,
            });
            open = (name == "a").then(|| found.len() - 1);
        }
    }
    for link in &mut found {
        let text = decoded(&link.text);
        link.text = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(200)
            .collect();
    }
    found
}

fn is_picture(url: &str) -> bool {
    const PICTURES: [&str; 8] = ["jpg", "jpeg", "png", "webp", "gif", "avif", "tif", "tiff"];
    let path = url.split(['?', '#']).next().unwrap_or_default();
    path.rsplit_once('.')
        .is_some_and(|(_, ending)| PICTURES.iter().any(|p| ending.eq_ignore_ascii_case(p)))
}

/// The largest image of a `srcset`, such as `a.jpg 480w, b.jpg 1080w`
fn largest(set: &str) -> Option<String> {
    let mut found: Option<(f64, &str)> = None;
    let is_between = |c: char| c.is_whitespace() || c == ',';
    let mut rest = set.trim_start_matches(is_between);
    while !rest.is_empty() {
        let (url, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        // A comma belongs to the address, except at its end.
        let (size, after) = match url.ends_with(',') {
            true => ("", after),
            false => after.split_once(',').unwrap_or((after, "")),
        };
        let size = size.trim().trim_end_matches(['w', 'x']).parse().unwrap_or(1.0);
        if found.is_none_or(|(before, _)| size > before) {
            found = Some((size, url.trim_end_matches(',')));
        }
        rest = after.trim_start_matches(is_between);
    }
    found.map(|(_, url)| url.to_owned()).filter(|u| !u.is_empty())
}

/// The position of the `>` that ends a tag. One inside quotation marks does not.
fn tag_end(tag: &str) -> usize {
    let mut quote = None;
    for (i, c) in tag.char_indices() {
        match (quote, c) {
            (None, '>') => return i,
            (None, '"' | '\'') if tag[..i].trim_end().ends_with('=') => quote = Some(c),
            (Some(q), c) if q == c => quote = None,
            _ => {}
        }
    }
    tag.len()
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find(name).map(|at| at + from) {
        from = at + name.len();
        let is_whole = lower[..at].ends_with(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '/'));
        let Some(value) = tag[from..].trim_start().strip_prefix('=').filter(|_| is_whole) else {
            continue;
        };
        let value = value.trim_start();
        return Some(match value.chars().next()? {
            q @ ('"' | '\'') => value[1..].split(q).next().unwrap_or_default().into(),
            _ => value.split(char::is_whitespace).next().unwrap_or_default().into(),
        });
    }
    None
}

fn decoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out += &rest[..at];
        rest = &rest[at..];
        let entity = rest[1..].find(';').filter(|end| *end < 10).map(|end| &rest[1..=end]);
        let c = entity.and_then(|e| match e {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => {
                let number = e.strip_prefix('#')?;
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16),
                    None => number.parse(),
                };
                char::from_u32(code.ok()?)
            }
        });
        match (c, entity) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e.len() + 2..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links(page: &str) -> Vec<(String, String)> {
        let address = Url::parse("https://example.com/files/index.html").unwrap();
        find(page, &address).into_iter().map(|l| (l.url, l.text)).collect()
    }

    #[test]
    fn links_of_a_page() {
        let page = r##"<!doctype html><base href="/pool/"><!-- <a href="no.zip">no</a> -->
            <A class=x HREF='a.zip?x=1&amp;y=2'>The <b>first</b>&nbsp;
            file</A> <a data-href="wrong" href=b.iso>b &#38; c</a>
            <a href="a.zip?x=1&y=2#again">again</a> <a href="javascript:void 0">script</a>
            <script>"<a href='no2.zip'>"</script> <img alt="A > B" src="https://cdn.example.org/ä.png">
            <img src="s.jpg" srcset="m.jpg 480w, l,1.jpg 1080w,s.jpg 90w"><img srcset="one.jpg, two.jpg 2x">
            <a href="large.JPG?x=1"><img src="small.jpg" alt="Pier"></a> <a href="magnet:?xt=urn:btih:abc">m</a>"##;
        let expected = [
            ("https://example.com/pool/a.zip?x=1&y=2", "The first file"),
            ("https://example.com/pool/b.iso", "b & c"),
            ("https://cdn.example.org/%C3%A4.png", "A > B"),
            ("https://example.com/pool/l,1.jpg", ""),
            ("https://example.com/pool/two.jpg", ""),
            ("https://example.com/pool/large.JPG?x=1", "Pier"),
            ("magnet:?xt=urn:btih:abc", "m"),
        ];
        assert_eq!(links(page), expected.map(|(a, b)| (a.to_owned(), b.to_owned())));
    }

    #[test]
    fn images_are_told_from_links() {
        let page = r#"<a href="about">About us</a><img src="photo?id=1"><a href="photo?id=2">2</a><img src="photo?id=2">
            <video src="film.mp4"></video><picture><source srcset="wide.avif 2x"></picture><video><source src="b.mp4"></video>"#;
        let address = Url::parse("https://example.com/").unwrap();
        let pictures = find(page, &address).into_iter().filter(|l| l.picture);
        let pictures: Vec<_> = pictures.map(|l| l.url.replace("https://example.com/", "")).collect();
        assert_eq!(pictures, ["photo?id=1", "photo?id=2", "wide.avif"]);
    }

    #[test]
    fn broken_pages() {
        for page in [
            "",
            "<",
            "<a",
            "<a href",
            "<a href=",
            "<a href=\"x",
            "a<b&",
            "<!--",
            "&#xffffffff;<img src=>",
            "<a href=\"é",
        ] {
            links(page);
        }
        assert_eq!(links("<a href=x.zip>é").len(), 1);
    }
}
