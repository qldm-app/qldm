#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !qldm_host::called_by_our_extension(&args) {
        eprintln!("qldm-host is started by the browser extension. `qldm browser install` sets it up.");
        return ExitCode::from(2);
    }
    #[cfg(windows)]
    if let Ok(places) = qldm_host::register::Places::usual() {
        qldm_host::register::note_seen(&places);
    }
    match qldm_host::serve(&mut std::io::stdin().lock(), &mut std::io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("qldm-host: {e}");
            ExitCode::FAILURE
        }
    }
}
