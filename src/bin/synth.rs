#[cfg(target_os = "linux")]
#[path = "../alsa_runtime.rs"]
mod alsa_runtime;

#[cfg(target_os = "linux")]
#[path = "../bank_reload.rs"]
mod bank_reload;

#[cfg(target_os = "linux")]
#[path = "../effect_reload.rs"]
mod effect_reload;

#[cfg(target_os = "linux")]
#[path = "../monitor.rs"]
mod monitor;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    match alsa_runtime::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("synth: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("synth requires Linux with ALSA; use the ARM64 Docker environment.");
    std::process::ExitCode::FAILURE
}
