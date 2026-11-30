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
            let code = dock::run();
            hotdock::process::leave(code as u32)
        }
    };
    std::process::exit(code);
}
