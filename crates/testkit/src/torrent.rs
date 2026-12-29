//! Creates torrents for tests.

use aws_lc_rs::digest::{SHA1_FOR_LEGACY_USE_ONLY, digest};

pub fn torrent(name: &str, files: &[(&[&str], &[u8])], piece: usize) -> Vec<u8> {
    fn text(out: &mut Vec<u8>, t: &[u8]) {
        out.extend(format!("{}:", t.len()).bytes());
        out.extend(t);
    }
    let mut all = Vec::new();
    let mut list = Vec::new();
    for (path, content) in files {
        all.extend(*content);
        list.extend(format!("d6:lengthi{}e4:pathl", content.len()).bytes());
        path.iter().for_each(|p| text(&mut list, p.as_bytes()));
        list.extend(b"ee");
    }
    let pieces: Vec<u8> = all
        .chunks(piece)
        .flat_map(|p| digest(&SHA1_FOR_LEGACY_USE_ONLY, p).as_ref().to_vec())
        .collect();
    let mut out = b"d4:infod".to_vec();
    if files[0].0.is_empty() {
        out.extend(format!("6:lengthi{}e", all.len()).bytes());
    } else {
        out.extend(b"5:filesl");
        out.extend(list);
        out.push(b'e');
    }
    out.extend(b"4:name");
    text(&mut out, name.as_bytes());
    out.extend(format!("12:piece lengthi{piece}e6:pieces").bytes());
    text(&mut out, &pieces);
    out.extend(b"ee");
    out
}
