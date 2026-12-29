use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use qldm_torrent::{Job, Options, Order, Share, Torrents};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, name) = (PathBuf::from(&args[0]), args[1].clone());
    let rate = std::env::var("GIVE_RATE")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(0);
    let sizes = args[2..]
        .iter()
        .map(|n| (n.parse::<f64>().unwrap() * testkit::MB as f64) as usize);
    let contents: Vec<Vec<u8>> = sizes
        .enumerate()
        .map(|(i, n)| testkit::noise(n, i as u32 + 1))
        .collect();
    let names: Vec<String> = (1..=contents.len()).map(|i| format!("Part {i:02}.bin")).collect();
    let paths: Vec<[&str; 2]> = names.iter().map(|n| ["Data", n.as_str()]).collect();
    let files: Vec<(&[&str], &[u8])> = paths.iter().zip(&contents).map(|(p, c)| (&p[..], &c[..])).collect();
    let root = dir.join(&name);
    std::fs::create_dir_all(root.join("Data")).unwrap();
    for (n, c) in names.iter().zip(&contents) {
        std::fs::write(root.join("Data").join(n), c).unwrap();
    }
    let bytes = testkit::torrent(&name, &files, 1 << 20);
    let file = dir.join(format!("{name}.torrent"));
    std::fs::write(&file, &bytes).unwrap();
    drop(files);
    drop(contents);

    let options = Options {
        listen: Some("127.0.0.1:0".parse().unwrap()),
        search: false,
        ..Default::default()
    };
    let torrents = Torrents::new(&dir.join(format!("{name} (session)")), options);
    torrents.set_limits(0, rate);
    let info = torrents.remember(&bytes).unwrap();
    let share = Share { on: true, ratio: 0. };
    let order = Order {
        link: format!("magnet:?xt=urn:btih:{}", info.hash),
        chosen: None,
        dir,
        name: None,
        ledger: None,
        share,
        given: 0,
        only_look: false,
    };
    let job = Job::finished(&root, order, &torrents).unwrap();
    job.share(share);
    let address = loop {
        match torrents.address() {
            Some(a) => break a,
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    println!("{}\nmagnet:?xt=urn:btih:{}\n{address}", file.display(), info.hash);
    let _ = std::io::stdin().read_to_end(&mut Vec::new());
}
