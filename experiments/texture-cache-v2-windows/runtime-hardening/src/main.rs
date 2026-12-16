// No game, launcher or production-cache mode. No fallback paths.
fn main()->std::process::ExitCode {
    #[cfg(windows)]
    {std::process::ExitCode::from(abcent_cav2_scratch_ledger::run_scratch_diagnostic())}
    #[cfg(not(windows))]
    {std::process::ExitCode::from(64)}
}
