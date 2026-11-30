//! The test station: a small program that stays open in a console window and does what
//! request files ask for. HotDock has to be built and tried on a real Windows desktop;
//! this lets that be driven from somewhere else by dropping a file into a folder.
//!
//! A request is `station\request.json`: `{"id": "a1", "steps": ["build", "test"]}`.
//! The answer is `station\result-a1.json`, with the output of each step in files next to
//! it. `station\alive.txt` is rewritten every few seconds while the station runs.
//!
//! Steps: `info` (which Rust is installed), `sum` (checksums of the source files, to see
//! that a copy is complete), `build`, `test` (runs hdtest), `run` and `stop` (the dock).
//! The older names `hd2build`, `hd2test`, `hd2run` and `hd2stop` mean the same.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

struct Station {
    /// The HotDock folder (where Cargo.toml is).
    root: PathBuf,
    /// Where requests arrive and answers go.
    folder: PathBuf,
}

fn main() {
    let root = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    if !root.join("Cargo.toml").is_file() {
        eprintln!("Burada Cargo.toml yok: {}", root.display());
        std::process::exit(2);
    }
    let station = Station { folder: root.join("station"), root };
    if let Err(error) = fs::create_dir_all(&station.folder) {
        eprintln!("Klasor acilamadi: {error}");
        std::process::exit(2);
    }
    // A request left over from before this start was meant for another run.
    let _ = fs::remove_file(station.folder.join("request.json"));
    say(&format!("Istasyon hazir. Klasor: {}", station.folder.display()));
    say("Bu pencere acik kaldikca calisir. Kapatmak icin pencereyi kapat.");
    loop {
        station.heartbeat("idle");
        if let Some(request) = station.take_request() {
            station.answer(&request);
        }
        sleep(Duration::from_millis(700));
    }
}

/// Seconds since 1970, and the time of day (UTC) as text.
fn now() -> (u64, String) {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let day = seconds % 86_400;
    (seconds, format!("{:02}:{:02}:{:02}", day / 3600, day % 3600 / 60, day % 60))
}

fn say(text: &str) {
    println!("[{} UTC] {text}", now().1);
}

/// FNV-1a, 64 bit: enough to tell whether two copies of a file are the same.
fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ *byte as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

/// What a tool did: its exit code (`None` if it could not be started or was stopped for
/// taking too long) and a note about that.
struct Ran {
    code: Option<i32>,
    note: Option<String>,
}

/// Runs a program and waits for it, with everything it prints going to `output`.
fn run(program: &Path, arguments: &[&str], folder: &Path, output: Option<&Path>, limit: Duration) -> Ran {
    let mut command = Command::new(program);
    command.args(arguments).current_dir(folder).stdin(Stdio::null());
    match output.map(File::create) {
        Some(Ok(file)) => {
            let Ok(second) = file.try_clone() else { return Ran { code: None, note: Some("the output file could not be shared".into()) } };
            command.stdout(file).stderr(second);
        }
        Some(Err(error)) => return Ran { code: None, note: Some(format!("the output file could not be made: {error}")) },
        None => {
            command.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return Ran { code: None, note: Some(format!("{} could not be started: {error}", program.display())) },
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ran { code: status.code(), note: None },
            Ok(None) if started.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Ran { code: None, note: Some(format!("stopped after {} seconds", limit.as_secs())) };
            }
            Ok(None) => sleep(Duration::from_millis(100)),
            Err(error) => return Ran { code: None, note: Some(format!("waiting failed: {error}")) },
        }
    }
}

/// What a program printed, as text.
fn printed(program: &str, arguments: &[&str]) -> String {
    match Command::new(program).args(arguments).stdin(Stdio::null()).output() {
        Ok(output) => format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr)),
        Err(error) => format!("{program} could not be started: {error}\n"),
    }
}

impl Station {
    fn dock_exe(&self) -> PathBuf {
        self.root.join("target").join("release").join("hotdock.exe")
    }

    fn heartbeat(&self, state: &str) {
        let line = format!("{} {} {state} dock={}\n", now().0, now().1, if self.dock_runs() { "running" } else { "stopped" });
        let _ = fs::write(self.folder.join("alive.txt"), line);
    }

    /// The waiting request, if there is a whole one. It is removed, so it runs once.
    fn take_request(&self) -> Option<Value> {
        let file = self.folder.join("request.json");
        let text = fs::read_to_string(&file).ok()?;
        // Half-written files do not read as a request yet; they are looked at again next time.
        let request: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        let _ = fs::remove_file(&file);
        Some(request)
    }

    /// Whether the dock (or its watchdog) is running. Windows is asked for its list of
    /// programs by name.
    fn dock_runs(&self) -> bool {
        printed("tasklist", &["/FI", "IMAGENAME eq hotdock.exe", "/FO", "CSV", "/NH"]).to_lowercase().contains("hotdock.exe")
    }

    /// Asks the dock to close the normal way; if it does not, ends it and has the Windows
    /// taskbar brought back.
    fn stop_dock(&self) -> &'static str {
        if !self.dock_runs() {
            return "was not running";
        }
        let exe = self.dock_exe();
        run(&exe, &["--quit"], &self.root, None, Duration::from_secs(10));
        for _ in 0..40 {
            if !self.dock_runs() {
                return "asked to close";
            }
            sleep(Duration::from_millis(200));
        }
        // Its watchdog starts it again when it is ended, so sweep a few times.
        for _ in 0..3 {
            if !self.dock_runs() {
                break;
            }
            let _ = printed("taskkill", &["/F", "/IM", "hotdock.exe"]);
            sleep(Duration::from_millis(700));
        }
        run(&exe, &["--restore"], &self.root, None, Duration::from_secs(10));
        "asked to close, then ended the process"
    }

    fn start_dock(&self) -> Result<(), String> {
        let exe = self.dock_exe();
        if !exe.is_file() {
            return Err("hotdock.exe is not built yet".into());
        }
        let mut command = Command::new(&exe);
        command.current_dir(&self.root).env_remove("HOTDOCK_DUMP").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // On its own: no console, and not ended together with this window.
            command.creation_flags(0x0000_0008 | 0x0000_0200);
        }
        command.spawn().map(|_| ()).map_err(|error| format!("hotdock.exe could not be started: {error}"))
    }

    /// The source files with their length and checksum, so that a copy made from far away
    /// can be compared with the original.
    fn sums(&self) -> Value {
        fn walk(root: &Path, folder: &Path, found: &mut Map<String, Value>) {
            let Ok(entries) = fs::read_dir(folder) else { return };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if path.file_name().is_some_and(|name| name != "target") {
                        walk(root, &path, found);
                    }
                } else if let (Ok(bytes), Ok(inside)) = (fs::read(&path), path.strip_prefix(root)) {
                    let name = inside.to_string_lossy().replace('\\', "/");
                    found.insert(name, json!(format!("{} {:016x}", bytes.len(), checksum(&bytes))));
                }
            }
        }
        let mut found = Map::new();
        for name in ["Cargo.toml", "Cargo.lock"] {
            if let Ok(bytes) = fs::read(self.root.join(name)) {
                found.insert(name.into(), json!(format!("{} {:016x}", bytes.len(), checksum(&bytes))));
            }
        }
        walk(&self.root, &self.root.join("src"), &mut found);
        walk(&self.root, &self.root.join("tools"), &mut found);
        Value::Object(found)
    }

    fn answer(&self, request: &Value) {
        let id: String = request["id"].as_str().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(40).collect();
        if id.is_empty() {
            say("Kimliksiz istek atlandi.");
            return;
        }
        let steps: Vec<String> = request["steps"].as_array().map(|steps| steps.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        say(&format!("Istek {id}: {}", steps.join(", ")));
        let was_running = self.dock_runs();
        let mut results = Vec::new();
        let mut ok = true;
        for step in &steps {
            self.heartbeat(&format!("busy:{step}"));
            let started = Instant::now();
            let mut result = self.step(&id, step);
            let good = result["ok"] == json!(true);
            result["step"] = json!(step);
            result["seconds"] = json!((started.elapsed().as_secs_f64() * 10.0).round() / 10.0);
            say(&format!("  {step}: {} ({} sn)", if good { "tamam" } else { "BASARISIZ" }, result["seconds"]));
            results.push(result);
            if !good {
                ok = false;
                break;
            }
        }
        // Whoever was using the dock gets it back, unless a step asked for it to stop.
        let asked_to_stop = steps.iter().any(|step| step == "stop" || step == "hd2stop");
        if was_running && !asked_to_stop && !self.dock_runs() {
            let back = self.start_dock();
            results.push(json!({ "step": "start (it was running before)", "ok": back.is_ok(), "error": back.err() }));
        }
        let answer = json!({ "id": id, "ok": ok, "finished": now().0, "steps": results });
        let file = self.folder.join(format!("result-{id}.json"));
        let unfinished = self.folder.join(format!("result-{id}.json.tmp"));
        let written = fs::write(&unfinished, serde_json::to_string_pretty(&answer).unwrap_or_default()).and_then(|_| fs::rename(&unfinished, &file));
        if let Err(error) = written {
            say(&format!("  Sonuc yazilamadi: {error}"));
        }
    }

    fn step(&self, id: &str, step: &str) -> Value {
        match step {
            "info" => {
                let file = format!("info-{id}.txt");
                let text = format!(
                    "{}\n{}\n{}\nfolder: {}\n",
                    printed("rustc", &["-vV"]),
                    printed("cargo", &["-V"]),
                    printed("cmd", &["/c", "ver"]),
                    self.root.display()
                );
                let written = fs::write(self.folder.join(&file), text);
                json!({ "ok": written.is_ok(), "file": file })
            }
            "sum" => {
                let file = format!("sum-{id}.json");
                let written = fs::write(self.folder.join(&file), serde_json::to_string_pretty(&self.sums()).unwrap_or_default());
                json!({ "ok": written.is_ok(), "file": file })
            }
            "build" | "hd2build" => {
                // A running program cannot be replaced by a new build of itself.
                let stopped = self.stop_dock();
                let file = format!("build-{id}.txt");
                let ran = run(
                    Path::new("cargo"),
                    &["build", "--release", "--locked", "--color", "never"],
                    &self.root,
                    Some(&self.folder.join(&file)),
                    Duration::from_secs(45 * 60),
                );
                json!({ "ok": ran.code == Some(0), "exitCode": ran.code, "error": ran.note, "file": file, "dockStopped": stopped })
            }
            "test" | "hd2test" => {
                let tester = self.root.join("target").join("release").join("hdtest.exe");
                if !tester.is_file() {
                    return json!({ "ok": false, "error": "hdtest.exe is not built yet" });
                }
                // The test starts the dock itself, ends it in several ways and checks that
                // the Windows taskbar comes back each time.
                let stopped = self.stop_dock();
                let folder = format!("test-{id}");
                let report = self.folder.join(&folder);
                let file = format!("test-{id}.txt");
                let ran = run(&tester, &[&report.to_string_lossy()], &self.root, Some(&self.folder.join(&file)), Duration::from_secs(6 * 60));
                // Whatever happened, the dock must not be left over without anyone using it.
                let left_over = self.dock_runs().then(|| self.stop_dock());
                json!({ "ok": ran.code == Some(0), "exitCode": ran.code, "error": ran.note, "folder": folder, "file": file, "dockStopped": stopped, "leftOver": left_over })
            }
            "run" | "hd2run" => {
                self.stop_dock();
                let started = self.start_dock();
                json!({ "ok": started.is_ok(), "error": started.err() })
            }
            "stop" | "hd2stop" => json!({ "ok": true, "how": self.stop_dock() }),
            other => json!({ "ok": false, "error": format!("unknown step: {other}") }),
        }
    }
}
