use qldm_mux::{Container, Order, SubtitleFile, join};

fn main() {
    let mut args = std::env::args().skip(1);
    let to: std::path::PathBuf = args.next().expect("an output").into();
    let title = args.next().expect("a title");
    let (mut files, mut subtitles, mut only_sound) = (Vec::new(), Vec::new(), false);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--sound" => only_sound = true,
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
        only_sound,
        subtitles,
        container: Container::by_ending(&ext).expect("mp4, m4a, webm, mkv, opus or mp3"),
        title,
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
