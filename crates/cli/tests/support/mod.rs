//! Shared by the CLI's test binaries: each test works in a directory of
//! its own under the temporary directory, and leaves nothing there.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Remove a test's directory `root`, whose daemon (if it started one, in
/// `root/rt`) was told to stop. A daemon that is still shutting down
/// writes its last files while the directory is being removed, which
/// leaves the directory behind; so this waits for it (and kills one that
/// does not go), and removes again until nothing is left.
pub fn remove_root(root: &Path) {
    let daemon = std::fs::read_to_string(root.join("rt/dreamerd.lock"))
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok());
    if let Some(pid) = daemon {
        let deadline = Instant::now() + Duration::from_secs(2);
        while platform::process_alive(pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        if platform::process_alive(pid) {
            let _ = std::process::Command::new("kill")
                .arg("-9")
                .arg(pid.to_string())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let _ = std::fs::remove_dir_all(root);
        if !root.exists() || Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A directory removed when the test ends, whether it passed or not.
pub struct Scratch(pub PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        remove_root(&self.0);
    }
}
