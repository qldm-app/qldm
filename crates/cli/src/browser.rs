//! Commands for the browser integration.

use std::io;
use std::process::ExitCode;

use clap::Subcommand;
use qldm_host::register::{Places, install, registered, uninstall};

#[derive(Subcommand)]
pub enum Browser {
    /// Register browser integration for Chrome, Edge, Brave, Chromium and Firefox
    Install,
    /// Unregister browser integration
    Uninstall,
    /// Show the registered program for each browser
    Status,
}

pub fn browser(command: Browser) -> io::Result<ExitCode> {
    let places = Places::usual()?;
    match command {
        Browser::Install => install(&places, &std::env::current_exe()?.with_file_name("qldm-host.exe"))?,
        Browser::Uninstall => uninstall(&places)?,
        Browser::Status => {
            let all = registered(&places);
            for (browser, host) in &all {
                let host = host
                    .as_ref()
                    .map_or("not registered".into(), |h| h.display().to_string());
                println!("{browser:<9} {host}");
            }
            if all.iter().any(|(_, host)| host.is_none()) {
                return Ok(ExitCode::from(crate::EXIT_PAUSED));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
