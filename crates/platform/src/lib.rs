//! Where Dreamer keeps per-user runtime and state files, and the checks
//! that keep them private (owner-restricted runtime directories
//! and sockets).
//!
//! | Directory | Default | Override |
//! | --- | --- | --- |
//! | runtime (socket, lock) | `$XDG_RUNTIME_DIR/dreamer`, else `$TMPDIR/dreamer-<uid>`, else `/tmp/dreamer-<uid>` | `DREAMER_RUNTIME_DIR` |
//! | state (logs, action ledger) | `$XDG_STATE_HOME/dreamer`, else `~/.local/state/dreamer` | `DREAMER_STATE_DIR` |
//! | data (managed agent installs, Dreamer Web) | `$XDG_DATA_HOME/dreamer`, else `~/.local/share/dreamer` | `DREAMER_DATA_DIR` |

pub mod install;
pub mod usage;

use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub fn uid() -> u32 {
    rustix::process::getuid().as_raw()
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

pub fn runtime_dir() -> PathBuf {
    if let Some(d) = env_dir("DREAMER_RUNTIME_DIR") {
        return d;
    }
    if let Some(d) = env_dir("XDG_RUNTIME_DIR") {
        return d.join("dreamer");
    }
    let base = env_dir("TMPDIR").unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join(format!("dreamer-{}", uid()))
}

pub fn state_dir() -> PathBuf {
    if let Some(d) = env_dir("DREAMER_STATE_DIR") {
        return d;
    }
    if let Some(d) = env_dir("XDG_STATE_HOME") {
        return d.join("dreamer");
    }
    env_dir("HOME")
        .unwrap_or_else(|| PathBuf::from("/"))
        .join(".local/state/dreamer")
}

/// Data Dreamer installs and keeps for the user, such as managed agent
/// harnesses and the Dreamer Web component. The same place on macOS and Linux.
pub fn data_dir() -> PathBuf {
    if let Some(d) = env_dir("DREAMER_DATA_DIR") {
        return d;
    }
    if let Some(d) = env_dir("XDG_DATA_HOME") {
        return d.join("dreamer");
    }
    env_dir("HOME")
        .unwrap_or_else(|| PathBuf::from("/"))
        .join(".local/share/dreamer")
}

pub fn socket_path() -> PathBuf {
    runtime_dir().join("dreamerd.sock")
}

/// The JSON-RPC endpoint, beside the native socket.
pub fn rpc_socket_path() -> PathBuf {
    runtime_dir().join("dreamerd.rpc.sock")
}

/// The longest Unix socket path the system accepts, in bytes (the size of
/// `sun_path`, less its terminating NUL).
pub const SOCKET_PATH_MAX: usize = if cfg!(target_os = "macos") { 103 } else { 107 };

/// Refuse a socket path the system could not bind, before trying, with a
/// reason a person can act on.
pub fn check_socket_path(p: &Path) -> Result<(), String> {
    let n = p.as_os_str().len();
    if n > SOCKET_PATH_MAX {
        return Err(format!(
            "the socket path {} is {n} bytes, longer than the {SOCKET_PATH_MAX} this system allows; \
             use a shorter DREAMER_RUNTIME_DIR",
            p.display()
        ));
    }
    Ok(())
}

pub fn lock_path() -> PathBuf {
    runtime_dir().join("dreamerd.lock")
}

pub fn log_path() -> PathBuf {
    state_dir().join("dreamerd.log")
}

pub fn ledger_path() -> PathBuf {
    state_dir().join("actions.jsonl")
}

/// Create `dir` (mode 0700) or check that the existing one belongs to this
/// user and is closed to everyone else. Never loosens or takes over a
/// directory it does not own.
pub fn private_dir(dir: &Path) -> Result<(), String> {
    match std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
    {
        Ok(()) => {}
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    }
    let meta = std::fs::symlink_metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    if meta.uid() != uid() {
        return Err(format!(
            "{} belongs to uid {}, not this user ({}); refusing to use it",
            dir.display(),
            meta.uid(),
            uid()
        ));
    }
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(format!(
            "{} is accessible to other users (mode {mode:o}); it must be 0700 (chmod 700 {})",
            dir.display(),
            dir.display()
        ));
    }
    Ok(())
}

/// Restrict a file (the socket, the log) to its owner.
pub fn owner_only(path: &Path) -> Result<(), String> {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The desktop's log in the state directory: what it writes to standard
/// error when no terminal reads it (started from a launcher, Finder, or a
/// desktop file), so a crash leaves its panic and backtrace behind.
pub fn desktop_log_path() -> PathBuf {
    state_dir().join("dreamer.log")
}

/// Past this size the log starts again, keeping the one before as
/// `<name>.1`.
pub const LOG_KEEP_BYTES: u64 = 4 * 1024 * 1024;

/// Send this process's standard error, and that of every process it
/// starts from now on, to the end of `path` (see [`open_log`]).
pub fn stderr_to_log(path: &Path) -> Result<(), String> {
    let file = open_log(path)?;
    rustix::stdio::dup2_stderr(&file).map_err(|e| format!("{}: {e}", path.display()))
}

/// Open `path` to append to it (mode 0600, in a private directory). A log
/// over [`LOG_KEEP_BYTES`] is moved to `<path>.1` first, replacing the one
/// there.
pub fn open_log(path: &Path) -> Result<std::fs::File, String> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        private_dir(dir)?;
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > LOG_KEEP_BYTES) {
        let mut older = path.as_os_str().to_owned();
        older.push(".1");
        std::fs::rename(path, &older).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    owner_only(path)?;
    Ok(file)
}

/// Detach from the launching terminal: a new session has no controlling
/// terminal, so closing the terminal or SSH session sends it no hangup.
pub fn detach_session() -> Result<(), String> {
    rustix::process::setsid()
        .map(drop)
        .map_err(|e| format!("setsid: {e}"))
}

/// Whether a process with this pid exists.
pub fn process_alive(pid: u32) -> bool {
    rustix::process::Pid::from_raw(pid as i32)
        .is_some_and(|p| rustix::process::test_kill_process(p).is_ok())
}

/// Ask a process to stop (SIGTERM).
pub fn terminate(pid: u32) -> Result<(), String> {
    let p = rustix::process::Pid::from_raw(pid as i32).ok_or("invalid pid")?;
    rustix::process::kill_process(p, rustix::process::Signal::TERM)
        .map_err(|e| format!("kill {pid}: {e}"))
}

/// Signal a whole process group: SIGTERM, or SIGKILL with `force`.
pub fn terminate_group(pgid: u32, force: bool) -> Result<(), String> {
    let p = rustix::process::Pid::from_raw(pgid as i32).ok_or("invalid process group")?;
    let signal = if force {
        rustix::process::Signal::KILL
    } else {
        rustix::process::Signal::TERM
    };
    rustix::process::kill_process_group(p, signal).map_err(|e| format!("kill -{pgid}: {e}"))
}

/// The pid recorded in the daemon's startup lock, if any.
pub fn lock_holder() -> Option<u32> {
    std::fs::read_to_string(lock_path())
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// The session a process belongs to (diagnostics and tests).
pub fn session_of(pid: u32) -> Option<u32> {
    let p = rustix::process::Pid::from_raw(pid as i32)?;
    rustix::process::getsid(Some(p))
        .ok()
        .map(|s| s.as_raw_nonzero().get() as u32)
}

/// Hand memory that the allocator holds but no longer uses back to the
/// system: glibc's `malloc_trim`, or macOS's malloc pressure relief. A
/// daemon that has just dropped many terminal mirrors calls this so its
/// resident size shrinks with them. Elsewhere it does nothing.
#[allow(unsafe_code)]
pub fn release_free_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        // SAFETY: malloc_trim takes a plain size and only touches the
        // allocator's own free lists, under its own lock.
        unsafe {
            malloc_trim(0);
        }
    }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        // SAFETY: a null zone means every zone and a goal of 0 means as
        // much as possible; the call only releases free pages.
        unsafe {
            malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
}

/// Bytes the allocator has handed out and not had back, without the freed
/// memory it keeps for reuse: what a process really holds, where resident
/// size also counts retained free pages. `None` where it cannot tell.
#[allow(unsafe_code)]
pub fn heap_in_use() -> Option<u64> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        #[repr(C)]
        struct Mallinfo2 {
            arena: usize,
            ordblks: usize,
            smblks: usize,
            hblks: usize,
            hblkhd: usize,
            usmblks: usize,
            fsmblks: usize,
            uordblks: usize,
            fordblks: usize,
            keepcost: usize,
        }
        unsafe extern "C" {
            fn mallinfo2() -> Mallinfo2;
        }
        // SAFETY: mallinfo2 (glibc 2.33+) takes nothing and returns a
        // plain struct by value.
        let m = unsafe { mallinfo2() };
        Some((m.uordblks + m.hblkhd) as u64)
    }
    #[cfg(target_os = "macos")]
    {
        #[repr(C)]
        #[derive(Default)]
        struct MallocStatistics {
            blocks_in_use: u32,
            size_in_use: usize,
            max_size_in_use: usize,
            size_allocated: usize,
        }
        unsafe extern "C" {
            fn malloc_zone_statistics(zone: *mut std::ffi::c_void, stats: *mut MallocStatistics);
        }
        let mut s = MallocStatistics::default();
        // SAFETY: a null zone sums every zone into the struct we own.
        unsafe { malloc_zone_statistics(std::ptr::null_mut(), &mut s) };
        Some(s.size_in_use as u64)
    }
    #[cfg(not(any(all(target_os = "linux", target_env = "gnu"), target_os = "macos")))]
    {
        None
    }
}

/// A process's physical footprint on macOS, in bytes: the memory the
/// kernel charges it for (dirty and compressed pages, as Activity Monitor
/// shows), which leaves out free pages the allocator still has mapped but
/// that resident size counts. `None` elsewhere, or when the process is
/// gone or belongs to another user.
#[allow(unsafe_code)]
pub fn phys_footprint(pid: u32) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        /// `struct rusage_info_v2` from <sys/resource.h>, field for field.
        #[repr(C)]
        #[derive(Default)]
        struct RusageInfoV2 {
            uuid: [u8; 16],
            user_time: u64,
            system_time: u64,
            pkg_idle_wkups: u64,
            interrupt_wkups: u64,
            pageins: u64,
            wired_size: u64,
            resident_size: u64,
            phys_footprint: u64,
            /// From `ri_proc_start_abstime` to `ri_diskio_byteswritten`.
            rest: [u64; 10],
        }
        const RUSAGE_INFO_V2: std::ffi::c_int = 2;
        unsafe extern "C" {
            fn proc_pid_rusage(
                pid: std::ffi::c_int,
                flavor: std::ffi::c_int,
                buffer: *mut RusageInfoV2,
            ) -> std::ffi::c_int;
        }
        let pid = std::ffi::c_int::try_from(pid).ok()?;
        let mut info = RusageInfoV2::default();
        // SAFETY: for RUSAGE_INFO_V2 the kernel writes at most
        // `sizeof(struct rusage_info_v2)` bytes, which is the size of the
        // struct we own and pass.
        let rc = unsafe { proc_pid_rusage(pid, RUSAGE_INFO_V2, &mut info) };
        (rc == 0).then_some(info.phys_footprint)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both readings of a 128 MiB block, in one test and in this order:
    /// another test's block would move process-wide readings, and once a
    /// block is freed the allocator may keep its pages, so a later block
    /// can reuse them without growing the footprint.
    #[test]
    fn memory_readings_follow_a_large_block() {
        footprint_follows_a_written_block();
        heap_in_use_follows_a_large_allocation();
    }

    /// The allocator statistics are read through hand-written C structs; a
    /// wrong layout would read the wrong field. Other tests share the heap
    /// and allocate or free a little meanwhile, so the block is large and
    /// the bounds leave room for them.
    fn heap_in_use_follows_a_large_allocation() {
        const BLOCK: u64 = 128 << 20;
        const SLACK: u64 = 32 << 20;
        let Some(before) = heap_in_use() else {
            return;
        };
        let block = vec![1u8; BLOCK as usize];
        let during = heap_in_use().unwrap_or(0);
        assert!(
            during + SLACK >= before + BLOCK,
            "{before} then {during} with 128 MiB more held"
        );
        drop(block);
        release_free_memory();
        let after = heap_in_use().unwrap_or(u64::MAX);
        assert!(
            after + BLOCK <= during + SLACK,
            "{during} then {after} after freeing 128 MiB"
        );
    }

    #[test]
    fn private_dirs_are_created_closed_and_open_ones_refused() {
        let base = std::env::temp_dir().join(format!("dreamer-platform-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("rt");
        private_dir(&dir).expect("create");
        let mode = std::fs::metadata(&dir).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        private_dir(&dir).expect("reuse");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let err = private_dir(&dir).expect_err("open dir refused");
        assert!(err.contains("must be 0700"), "{err}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The rusage struct is hand-written; a wrong layout would read another
    /// field. A block written page by page must show in the footprint.
    fn footprint_follows_a_written_block() {
        const BLOCK: u64 = 128 << 20;
        const SLACK: u64 = 32 << 20;
        let me = std::process::id();
        if !cfg!(target_os = "macos") {
            assert_eq!(phys_footprint(me), None);
            return;
        }
        let before = phys_footprint(me).expect("footprint of this process");
        let block = vec![1u8; BLOCK as usize];
        let during = phys_footprint(me).unwrap_or(0);
        assert!(
            during + SLACK >= before + BLOCK && during <= before + 2 * BLOCK + SLACK,
            "{before} then {during} with 128 MiB more written"
        );
        drop(block);
    }

    #[test]
    fn this_process_is_alive_and_has_a_session() {
        assert!(process_alive(std::process::id()));
        assert!(session_of(std::process::id()).is_some());
    }
}

/// This machine's name, as the system has it (`uname -n`): it may carry a
/// domain. `localhost` when the system has none.
pub fn host_name() -> String {
    let name = rustix::system::uname()
        .nodename()
        .to_string_lossy()
        .trim()
        .to_owned();
    if name.is_empty() {
        "localhost".into()
    } else {
        name
    }
}

/// The name for a tmux session nobody named, on the machine called `host`:
/// the host's short name (up to its first `.`), with what a tmux session
/// name cannot hold (`.` and `:`) or a shell would trip on turned into
/// `-`; then `-2`, `-3`, ... while `taken` says the name is in use.
pub fn session_name(host: &str, taken: impl Fn(&str) -> bool) -> String {
    let short: String = host
        .split('.')
        .next()
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let base = if short.trim_matches('-').is_empty() {
        "main".to_owned()
    } else {
        short
    };
    if !taken(&base) {
        return base;
    }
    (2u32..)
        .map(|n| format!("{base}-{n}"))
        .find(|n| !taken(n))
        .unwrap_or(base)
}

#[cfg(test)]
mod session_name_tests {
    use super::session_name;

    #[test]
    fn a_session_is_named_after_the_machine_and_numbered_when_taken() {
        assert_eq!(session_name("quark.local", |_| false), "quark");
        assert_eq!(
            session_name("Igors-MacBook-Pro.lan", |_| false),
            "Igors-MacBook-Pro"
        );
        assert_eq!(session_name("build box:1", |_| false), "build-box-1");
        assert_eq!(session_name("", |_| false), "main");
        assert_eq!(session_name("quark", |n| n == "quark"), "quark-2");
        assert_eq!(
            session_name("quark", |n| n == "quark" || n == "quark-2"),
            "quark-3"
        );
    }
}

/// Whether `name` is an environment variable's name as a manifest may
/// ask for it: letters, digits and `_`, not starting with a digit.
pub fn env_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The values `names` have in the user's shell now: what an interactive
/// login shell (`$SHELL -i -l`, so both the profile and the rc file are
/// read) has in its environment, asked at most `timeout`. A name the
/// shell does not export is left out; so is everything when the shell
/// gives no answer. A value is its first line.
///
/// The values are returned to the caller and written nowhere.
pub fn shell_env(
    names: &[String],
    timeout: std::time::Duration,
) -> std::collections::BTreeMap<String, String> {
    let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
    shell_env_of(&shell, names, timeout)
}

/// [`shell_env`], asking `shell`.
fn shell_env_of(
    shell: &std::ffi::OsStr,
    names: &[String],
    timeout: std::time::Duration,
) -> std::collections::BTreeMap<String, String> {
    const MARK: &str = "__DREAMER_ENV__";
    let mut found = std::collections::BTreeMap::new();
    if names.is_empty() {
        return found;
    }
    // Asked as the shell a terminal starts, which reads both of the user's
    // profiles; a shell that does not take those options (an older `dash`)
    // is asked more plainly.
    let asked: [&[&str]; 3] = [&["-i", "-l", "-c"], &["-l", "-c"], &["-c"]];
    let Some(text) = asked
        .iter()
        .find_map(|options| shell_output(shell, options, MARK, timeout))
    else {
        return found;
    };
    // The mark is a line of its own. Some shells also export what they
    // last ran (`_`), so the word alone can come up again further down.
    for line in text.lines().skip_while(|line| line.trim_end() != MARK) {
        if let Some((name, value)) = line.split_once('=')
            && names.iter().any(|n| n == name)
        {
            found.insert(name.to_owned(), value.to_owned());
        }
    }
    found
}

/// What `shell` prints for its environment after `mark`, started with
/// `options`; nothing when it does not start, does not answer in `timeout`,
/// or never prints the mark.
fn shell_output(
    shell: &std::ffi::OsStr,
    options: &[&str],
    mark: &str,
    timeout: std::time::Duration,
) -> Option<String> {
    let mut child = std::process::Command::new(shell)
        .args(options)
        // The mark comes after whatever the profile prints.
        .arg(format!("echo {mark}; exec /usr/bin/env"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = std::io::Read::read_to_end(&mut out, &mut text);
        let _ = tx.send(text);
    });
    let text = rx.recv_timeout(timeout).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    let text = String::from_utf8_lossy(&text).into_owned();
    text.lines()
        .any(|line| line.trim_end() == mark)
        .then_some(text)
}

#[cfg(test)]
mod shell_env_tests {
    use super::{env_name, shell_env_of};

    #[test]
    fn names_are_plain_and_values_come_from_the_shell_only_for_what_was_asked() {
        assert!(env_name("OPENAI_API_KEY") && env_name("_x1"));
        assert!(!env_name("") && !env_name("1A") && !env_name("A-B") && !env_name("A=B"));
        // A plain shell, not the user's own with its profile: HOME is
        // exported by every shell, and nothing else comes back.
        let sh = std::ffi::OsStr::new("/bin/sh");
        let wait = std::time::Duration::from_secs(20);
        let got = shell_env_of(
            sh,
            &["HOME".to_owned(), "DREAMER_NO_SUCH_VARIABLE".to_owned()],
            wait,
        );
        assert_eq!(got.keys().collect::<Vec<_>>(), ["HOME"]);
        assert!(got["HOME"].starts_with('/'));
        assert!(shell_env_of(sh, &[], wait).is_empty());
        // A shell that is not there gives nothing, and no error.
        let none = std::ffi::OsStr::new("/nonexistent/shell");
        assert!(shell_env_of(none, &["HOME".to_owned()], wait).is_empty());
    }
}

#[cfg(test)]
mod log_tests {
    use super::{LOG_KEEP_BYTES, open_log};
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    /// A crash's trace is appended after what came before, only its owner
    /// can read it, and a full log is kept once as `.1` rather than lost or
    /// left to grow.
    #[test]
    fn a_log_is_appended_private_and_kept_once_when_full() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = std::env::temp_dir().join(format!("dreamer-log-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("dreamer.log");
        open_log(&path)?.write_all(b"one\n")?;
        open_log(&path)?.write_all(b"two\n")?;
        assert_eq!(std::fs::read_to_string(&path)?, "one\ntwo\n");
        let mode = |p: &std::path::Path| -> std::io::Result<u32> {
            Ok(std::fs::metadata(p)?.permissions().mode() & 0o777)
        };
        assert_eq!(mode(&path)?, 0o600);
        assert_eq!(mode(&dir)?, 0o700);

        let full = vec![b'x'; LOG_KEEP_BYTES as usize + 1];
        std::fs::write(&path, &full)?;
        open_log(&path)?.write_all(b"three\n")?;
        assert_eq!(std::fs::read_to_string(&path)?, "three\n");
        assert_eq!(std::fs::read(dir.join("dreamer.log.1"))?, full);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
