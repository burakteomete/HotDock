#![windows_subsystem = "windows"]

use hotdock::{dock, instance, taskbar, watchdog};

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
        // Ask a running HotDock to close normally.
        Some("--quit") => {
            if instance::signal(instance::EXIT_EVENT) {
                0
            } else {
                1
            }
        }
        _ => {
            let code = dock::run();
            hotdock::process::leave(code as u32)
        }
    };
    std::process::exit(code);
}
