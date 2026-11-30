#![windows_subsystem = "windows"]

use hotdock::{dock, instance, log, startup, taskbar, watchdog};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let code = match arguments.first().map(String::as_str) {
        // The guard process the dock starts for itself.
        Some("--watchdog") => watchdog::run(&arguments[1..]),
        // Rescue: bring the Windows taskbar back, whatever state things are in.
        Some("--restore") => {
            taskbar::force_restore();
            0
        }
        // Run once by Windows at sign-in when the last session ended with the taskbar taken over.
        Some(startup::AFTER_SIGN_IN) => {
            let wait = arguments.get(1).and_then(|seconds| seconds.parse().ok()).unwrap_or(20);
            taskbar::after_sign_in(wait);
            0
        }
        // From Windows' list of installed apps (or a script): take HotDock away.
        Some("--uninstall") => hotdock::install::uninstall_from_windows(
            arguments.iter().any(|argument| argument == "--quiet"),
            arguments.iter().any(|argument| argument == "--keep-settings"),
        ),
        // Install without asking and without starting the installed copy.
        Some("--install") => hotdock::install::install_quietly(),
        // Ask a running HotDock to close normally.
        Some("--quit") => {
            if instance::signal(instance::EXIT_EVENT) {
                0
            } else {
                1
            }
        }
        _ => {
            if arguments.first().is_some_and(|argument| argument == startup::AUTOSTART) {
                log::info("Started by Windows at sign-in.");
            }
            // Started by the copy that just installed this one: it ends first.
            if let Some(pid) = arguments.iter().position(|argument| argument == "--wait-for").and_then(|at| arguments.get(at + 1)?.parse().ok()) {
                hotdock::install::wait_for(pid);
            }
            let code = dock::run();
            hotdock::process::leave(code as u32)
        }
    };
    std::process::exit(code);
}
