//! Test replacement for yt-dlp, the desktop program and the installer, selected by the name of the executable.

use std::env::consts::EXE_SUFFIX;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;

pub fn main() {
    let args: Vec<String> = std::env::args().collect();
    let name = Path::new(&args[0]).file_stem().unwrap().to_string_lossy().into_owned();
    if args.get(1).is_some_and(|a| a == "--version" || a == "-version") {
        return println!("2026.1.1");
    }
    let result = match name.as_str() {
        "yt-dlp" => yt_dlp(&args[1..]),
        // An update on macOS starts the new version of the desktop program.
        "qldm-desktop" if args.get(1).is_some_and(|a| a == "--restart") => setup(&args[1..]),
        "qldm-desktop" => desktop(&args[1..]),
        "setup" | "QLDM" => setup(&args[1..]),
        _ if args.get(1).is_some_and(|a| a == "install") => install_here(args.get(2)),
        _ if args.get(1).is_some_and(|a| a == "check-film") => {
            crate::media::check(Path::new(&args[2]));
            Ok(())
        }
        _ if args.get(1).is_some_and(|a| a == "films-for-pages") => {
            crate::media::for_pages(Path::new(&args[2]));
            Ok(())
        }
        _ if args.get(1).is_some_and(|a| a == "fill") => fill(args.get(2).and_then(|n| n.parse().ok()).unwrap_or(0)),
        _ => Ok(()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn fill(count: usize) -> Result<(), String> {
    let mut client = qldm_ipc::started("stand-in").map_err(|e| e.to_string())?;
    for i in 0..count {
        let new = qldm_ipc::NewDownload {
            url: format!("http://127.0.0.1:1/file-{i}.{}", ["zip", "mp4", "pdf"][i % 3]),
            paused: true,
            ..Default::default()
        };
        client
            .call(qldm_ipc::Request::Add(Box::new(new)))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn desktop(args: &[String]) -> Result<(), String> {
    let file = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name("desktop.txt");
    let mut log = std::fs::read_to_string(&file).unwrap_or_default();
    log += &format!("{}\n", args.join(" "));
    std::fs::write(file, log).map_err(|e| e.to_string())
}

fn setup(args: &[String]) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let data = qldm_ipc::data_dir().map_err(text)?;
    std::fs::write(data.join("setup.txt"), args.join(" ")).map_err(text)?;
    if data.join("broken").exists() {
        return Err("broken".into());
    }
    let daemon = qldm_ipc::running("setup").map_err(|e| e.to_string())?;
    let mut daemon = daemon.ok_or("there is no daemon")?;
    daemon.call(qldm_ipc::Request::Shutdown).map_err(|e| e.to_string())?;
    // Like an installer, it runs longer than the daemon.
    while daemon.call(qldm_ipc::Request::Status).is_ok() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Ok(())
}

fn yt_dlp(args: &[String]) -> Result<(), String> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).map_err(|e| e.to_string())?;
    let option = |name: &str| {
        let line = input.lines().find_map(|l| l.strip_prefix(name))?;
        Some(line.trim().trim_matches('\'').replace("'\"'\"'", "'"))
    };
    let mut headers = String::new();
    for (name, value) in [
        ("Referer", option("--referer")),
        ("User-Agent", option("--user-agent")),
        (
            "Cookie",
            option("--add-headers").and_then(|h| Some(h.strip_prefix("Cookie:")?.to_string())),
        ),
        ("X-List", args.contains(&"--yes-playlist".into()).then(|| "yes".into())),
        ("X-Command-Line", Some(args.join(" "))),
    ] {
        if let Some(v) = value {
            headers += &format!("{name}: {v}\r\n");
        }
    }
    let from = args.iter().position(|a| a == "--").ok_or("no address")?;
    for url in &args[from + 1..] {
        look_at(url, &headers)?;
    }
    Ok(())
}

fn look_at(url: &str, headers: &str) -> Result<(), String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or(format!("ERROR: Unsupported URL: {url}"))?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let mut answer = Vec::new();
    let mut ask = || -> std::io::Result<()> {
        answer.clear();
        let mut conn = TcpStream::connect(host)?;
        write!(
            conn,
            "GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n{headers}\r\n"
        )?;
        conn.read_to_end(&mut answer)?;
        Ok(())
    };
    // yt-dlp repeats a request whose connection was lost.
    ask()
        .or_else(|_| ask())
        .map_err(|e| format!("ERROR: [generic] x: Unable to download webpage: {e}"))?;
    let answer = String::from_utf8_lossy(&answer).into_owned();
    let (_, body) = answer.split_once("\r\n\r\n").unwrap_or_default();
    if body.starts_with("ERROR:") {
        return Err(body.into());
    }
    println!("{body}");
    Ok(())
}

fn install_here(dir: Option<&String>) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    install(&program, Path::new(dir.ok_or("no folder")?));
    Ok(())
}

pub fn install(program: &Path, dir: &Path) {
    assert!(
        program.exists(),
        "{} is missing: run all tests of the package, or --examples too",
        program.display()
    );
    std::fs::create_dir_all(dir.join("yt-dlp")).unwrap();
    std::fs::copy(program, dir.join("yt-dlp").join(format!("yt-dlp{EXE_SUFFIX}"))).unwrap();
    std::fs::copy(program, dir.join(format!("qjs{EXE_SUFFIX}"))).unwrap();
    let list = r#"[{"name": "yt-dlp", "version": "2026.1.1", "purpose": "extracts videos from websites", "license": "Unlicense", "site": "https://github.com/yt-dlp/yt-dlp"}]"#;
    std::fs::write(dir.join("components.json"), list).unwrap();
}
