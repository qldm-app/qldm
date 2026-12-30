use qldm_mux::{About, Container, Cut, Order, SubtitleFile, join};

fn main() {
    let mut args = std::env::args().skip(1);
    let to: std::path::PathBuf = args.next().expect("an output").into();
    let title = args.next().expect("a title");
    let (mut files, mut subtitles, mut only_sound) = (Vec::new(), Vec::new(), false);
    let mut cut = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--sound" => only_sound = true,
            "--cut" => {
                let mut second = || args.next().and_then(|n| n.parse().ok()).expect("seconds");
                cut = Some(Cut {
                    from: second(),
                    to: second(),
                    bases: Vec::new(),
                });
            }
            "--sub" => subtitles.push(SubtitleFile {
                language: args.next().expect("a language"),
                path: args.next().expect("a file").into(),
                name: "Test".into(),
            }),
            _ => files.push(a.into()),
        }
    }
    let ext = to.extension().unwrap_or_default().to_string_lossy().into_owned();
    let order = Order {
        files,
        pieces: Vec::new(),
        only_sound,
        subtitles,
        container: Container::by_ending(&ext).expect("mp4, m4a, webm, mkv, opus or mp3"),
        title,
        about: About::default(),
        cut,
        to,
    };
    match join(&order, &|| false) {
        Ok(seconds) => println!("{seconds:.3}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
