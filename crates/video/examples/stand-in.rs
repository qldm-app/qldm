fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    if let Some(end) = qldm_video::mp3::main() {
        return end;
    }
    testkit::stand_in::main();
    std::process::ExitCode::SUCCESS
}
