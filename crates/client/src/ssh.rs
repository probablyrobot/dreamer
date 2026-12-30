//! The command that reaches a remote daemon through system OpenSSH.
//!
//! There are two escaping layers, and both are handled here:
//!
//! 1. **Local process arguments.** `ssh` is run from an argv, never through
//!    a local shell, so each argument arrives exactly as built.
//! 2. **The remote command.** sshd hands the command string to the remote
//!    user's login shell (`$SHELL -c`). It is built from words, each quoted
//!    for a POSIX shell, so a path or socket name reaches the remote `dream`
//!    unchanged whatever it contains.
//!
//! The remote command is fixed: `dream bridge --stdio` with the remote tmux
//! options. Application data never goes into these arguments; it travels
//! inside the protocol. The user's SSH configuration decides everything
//! else (aliases, keys, agents, `known_hosts`, jump hosts): nothing here
//! overrides host-key checking, enables agent forwarding, or opens a port.

use std::fmt;

/// Where and how to reach one remote daemon.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Remote {
    /// An SSH destination: a host alias from the user's SSH configuration,
    /// `user@host`, or an `ssh://` URI.
    pub destination: String,
    /// The remote `dream` executable. `None` runs `dream` from the remote
    /// shell's `PATH`. A leading `~/` is expanded by the remote shell.
    pub dream: Option<String>,
    /// tmux options for the remote daemon, if it has to be started.
    pub tmux: Option<String>,
    pub tmux_socket: Option<String>,
    pub tmux_socket_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshError {
    /// The destination is empty, or could be read as an `ssh` option.
    BadDestination(String),
    /// A remote word contains a control character (such as a newline),
    /// which no remote shell quotes portably.
    BadWord(String),
}

impl fmt::Display for SshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SshError::BadDestination(d) => write!(f, "`{d}` is not a usable SSH destination"),
            SshError::BadWord(w) => write!(f, "{w:?} contains a control character"),
        }
    }
}

impl std::error::Error for SshError {}

/// How the connection is being made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A first connection: SSH may ask for a passphrase or a host-key
    /// decision through the user's askpass facilities.
    Interactive,
    /// An automatic reconnect: `BatchMode=yes`, so SSH fails instead of
    /// prompting, and a failure is reported rather than retried tightly.
    Batch,
}

/// The argv for `ssh` (element 0 is `ssh_program`).
pub fn command(ssh_program: &str, remote: &Remote, mode: Mode) -> Result<Vec<String>, SshError> {
    check_destination(&remote.destination)?;
    let mut argv = vec![ssh_program.to_owned()];
    // No PTY, no agent or X11 forwarding: a pipe carrying the protocol.
    argv.extend(["-T", "-a", "-x"].map(String::from));
    if mode == Mode::Batch {
        argv.extend(["-o".into(), "BatchMode=yes".into()]);
    }
    argv.push("--".into());
    argv.push(remote.destination.clone());
    argv.push(remote_command(remote)?);
    Ok(argv)
}

/// The argv for the connection a daemon keeps to a host: [`command`] in
/// batch mode, with `-v`. The option changes nothing SSH negotiates or
/// asks; it only makes SSH say on its error output what it negotiated,
/// which [`Negotiation`] reads. Whoever runs this must take the lines
/// [`verbose_only`] names out of what it shows or keeps.
pub fn link_command(ssh_program: &str, remote: &Remote) -> Result<Vec<String>, SshError> {
    let mut argv = command(ssh_program, remote, Mode::Batch)?;
    let at = argv.iter().position(|a| a == "--").unwrap_or(1);
    argv.insert(at, "-v".into());
    Ok(argv)
}

/// What SSH negotiated for a connection, in OpenSSH's own names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Negotiated {
    /// The key exchange, such as `mlkem768x25519-sha256`.
    pub kex: String,
    /// The cipher for what the host sends, such as
    /// `chacha20-poly1305@openssh.com`.
    pub cipher: Option<String>,
}

impl Negotiated {
    /// Whether the key exchange is one of OpenSSH's post-quantum hybrids
    /// (`mlkem768x25519-sha256`, `sntrup761x25519-sha512` and its
    /// `@openssh.com` name): their names start with the post-quantum part.
    pub fn post_quantum(&self) -> bool {
        self.kex.starts_with("mlkem") || self.kex.starts_with("sntrup")
    }
}

/// Reads what SSH negotiated from the debug lines of `ssh -v`, one line at
/// a time, for one run of `ssh`.
///
/// A connection through a jump host (`ProxyJump`) prints the jump's
/// negotiation first, in the same words, and the destination's last. So
/// the newest lines win until SSH says it is sending the command, which
/// only the connection to the destination does; from then on nothing
/// changes, and only then is there an answer. A run that never negotiated
/// (one that reused a shared connection, `ControlMaster`) or an `ssh` that
/// says none of this has no answer, never a wrong one.
#[derive(Debug, Default)]
pub struct Negotiation {
    seen: Option<Negotiated>,
    settled: bool,
}

impl Negotiation {
    pub fn observe(&mut self, line: &str) {
        if self.settled {
            return;
        }
        let Some(said) = line.trim_end().strip_prefix("debug1: ") else {
            return;
        };
        let name = |rest: &str| {
            rest.split_whitespace()
                .next()
                .filter(|n| n.len() <= 128 && n.chars().all(|c| c.is_ascii_graphic()))
                .map(str::to_owned)
        };
        if let Some(rest) = said.strip_prefix("kex: algorithm: ") {
            // A new negotiation: nothing of an earlier one applies to it.
            self.seen = name(rest).map(|kex| Negotiated { kex, cipher: None });
        } else if let Some(rest) = said.strip_prefix("kex: server->client cipher: ") {
            if let Some(n) = &mut self.seen {
                n.cipher = name(rest);
            }
        } else if said.starts_with("Sending command: ") {
            self.settled = true;
        }
    }

    /// What the connection to the destination negotiated, once known.
    pub fn negotiated(&self) -> Option<&Negotiated> {
        self.seen.as_ref().filter(|_| self.settled)
    }
}

/// Whether a line of SSH's error output is there only because of `-v`:
/// its debug lines, and the few it prints unmarked at that level. What is
/// left is what SSH says without `-v`.
pub fn verbose_only(line: &str) -> bool {
    [
        "debug1: ",
        "debug2: ",
        "debug3: ",
        "OpenSSH_",
        "Authenticated to ",
        "Transferred: sent ",
        "Bytes per second: sent ",
    ]
    .iter()
    .any(|p| line.starts_with(p))
}

/// The argv for a visible first connection: the user's own `ssh` to the
/// destination, in a terminal, running `true`. With a terminal, SSH asks
/// its usual questions there (an unknown host key, a passphrase), and the
/// answers go into the user's own `known_hosts` and agent. Nothing is
/// answered or weakened for the user.
pub fn verify_command(ssh_program: &str, destination: &str) -> Result<Vec<String>, SshError> {
    check_destination(destination)?;
    Ok(vec![
        ssh_program.to_owned(),
        "--".into(),
        destination.to_owned(),
        "true".into(),
    ])
}

/// The argv for a quiet look at whether the destination is there at all:
/// `ssh` running `true`, asking nothing (`BatchMode`) and not waiting long.
/// It fails for many reasons that a visible first connection settles (an
/// unknown host key, a passphrase); only its words say which.
pub fn probe_command(ssh_program: &str, destination: &str) -> Result<Vec<String>, SshError> {
    check_destination(destination)?;
    Ok(vec![
        ssh_program.to_owned(),
        "-o".into(),
        "BatchMode=yes".into(),
        "-o".into(),
        "ConnectTimeout=5".into(),
        "--".into(),
        destination.to_owned(),
        "true".into(),
    ])
}

/// What `ssh` said when the destination's name is not one it can find
/// (`ssh: Could not resolve hostname NAME: ...`), from its error output.
pub fn unresolved(stderr: &str) -> Option<String> {
    stderr
        .lines()
        .map(str::trim)
        .find(|l| l.contains("Could not resolve hostname"))
        .map(|l| l.trim_start_matches("ssh: ").to_owned())
}

/// The one string sshd gives the remote shell.
pub fn remote_command(remote: &Remote) -> Result<String, SshError> {
    // With no `dream` named, prefer a server installed by `hosts.install`,
    // else `dream` on the remote PATH (decided by the remote `sh`).
    let mut words = match remote.dream.as_deref() {
        Some(dream) => vec![program(dream)?],
        None => vec!["sh".into(), "-c".into(), quote(FIND_DREAM)?, "sh".into()],
    };
    let mut add = |w: &str| -> Result<(), SshError> {
        words.push(quote(w)?);
        Ok(())
    };
    add("bridge")?;
    add("--stdio")?;
    if let Some(t) = &remote.tmux {
        add("--tmux")?;
        add(t)?;
    }
    if let Some(s) = &remote.tmux_socket {
        add("--tmux-socket")?;
        add(s)?;
    }
    if let Some(p) = &remote.tmux_socket_path {
        add("--tmux-socket-path")?;
        add(p)?;
    }
    Ok(words.join(" "))
}

/// Where `hosts.install` puts the current server, relative to `$HOME`.
pub const INSTALLED_DREAM: &str = ".local/share/dreamer/current/bin/dream";

/// Run the first `dream` there is, with the script's arguments: the server
/// `hosts.install` put there, `dream` from `PATH`, then `~/.local/bin`,
/// where a desktop install links it. The last one matters because a
/// command run over SSH gets the host's bare `PATH`, without what the
/// user's shell start-up files add.
const FIND_DREAM: &str = r#"for d in "$HOME/.local/share/dreamer/current/bin/dream" "$(command -v dream)" "$HOME/.local/bin/dream"; do [ -x "$d" ] && exec "$d" "$@"; done; echo "dream: not found" >&2; exit 127"#;

/// The argv for running a fixed POSIX `script` on the host with `args`.
/// The remote login shell sees only `sh -c '<script>' sh '<arg>'...`, the
/// same in any shell that accepts single quotes, so the script itself is
/// always run by `sh`. Scripts are constants in this program; arguments
/// are quoted words, never interpolated into the script.
pub fn script_command(
    ssh_program: &str,
    destination: &str,
    script: &str,
    args: &[&str],
    mode: Mode,
) -> Result<Vec<String>, SshError> {
    check_destination(destination)?;
    let mut words = vec!["sh".to_owned(), "-c".into(), quote(script)?, "sh".into()];
    for a in args {
        words.push(quote(a)?);
    }
    let mut argv = vec![ssh_program.to_owned()];
    argv.extend(["-T", "-a", "-x"].map(String::from));
    if mode == Mode::Batch {
        argv.extend(["-o".into(), "BatchMode=yes".into()]);
    }
    argv.push("--".into());
    argv.push(destination.to_owned());
    argv.push(words.join(" "));
    Ok(argv)
}

/// The executable word: quoted, except that a leading `~/` stays bare so
/// the remote shell expands it to the remote home.
fn program(path: &str) -> Result<String, SshError> {
    match path.strip_prefix("~/") {
        Some(rest) if !rest.is_empty() => Ok(format!("~/{}", quote(rest)?)),
        _ => quote(path),
    }
}

/// Quote one word for a POSIX shell: bare when plainly safe, otherwise in
/// single quotes with each `'` closed, escaped, and reopened.
pub fn quote(word: &str) -> Result<String, SshError> {
    if word.chars().any(char::is_control) {
        return Err(SshError::BadWord(word.to_owned()));
    }
    let safe = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
    Ok(if safe {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    })
}

fn check_destination(d: &str) -> Result<(), SshError> {
    let bad = d.is_empty()
        || d.starts_with('-')
        || d.chars().any(|c| c.is_whitespace() || c.is_control());
    if bad {
        Err(SshError::BadDestination(d.to_owned()))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(lines: &[&str]) -> Option<Negotiated> {
        let mut n = Negotiation::default();
        lines.iter().for_each(|l| n.observe(l));
        n.negotiated().cloned()
    }

    /// The lines are OpenSSH 10's own. Through a jump host the jump's
    /// negotiation comes first and the destination's is the answer; a later
    /// rekey of either changes nothing; and with no negotiation of its own
    /// (a shared connection) a run has no answer.
    #[test]
    fn the_negotiation_read_is_the_destinations_or_nothing() {
        let jump = [
            "debug1: kex: algorithm: mlkem768x25519-sha256",
            "debug1: kex: host key algorithm: ssh-ed25519",
            "debug1: kex: server->client cipher: chacha20-poly1305@openssh.com MAC: <implicit> compression: none",
            "debug1: kex: client->server cipher: chacha20-poly1305@openssh.com MAC: <implicit> compression: none",
            "Authenticated to jump ([192.0.2.1]:22) using \"publickey\".",
        ];
        let destination = [
            "debug1: kex: algorithm: curve25519-sha256",
            "debug1: kex: host key algorithm: ssh-ed25519",
            "debug1: kex: server->client cipher: aes128-ctr MAC: umac-64-etm@openssh.com compression: none",
            "debug1: kex: client->server cipher: aes256-ctr MAC: umac-64-etm@openssh.com compression: none",
        ];
        let rekey = ["debug1: kex: algorithm: sntrup761x25519-sha512"];
        let sending = ["debug1: Sending command: dream bridge --stdio"];

        let all = [&jump[..], &destination, &sending, &rekey].concat();
        let got = read(&all).expect("negotiated");
        assert_eq!(got.kex, "curve25519-sha256");
        assert_eq!(got.cipher.as_deref(), Some("aes128-ctr"));
        assert!(!got.post_quantum());

        let got = read(&[&jump[..], &sending].concat()).expect("negotiated");
        assert_eq!(got.kex, "mlkem768x25519-sha256");
        assert_eq!(got.cipher.as_deref(), Some("chacha20-poly1305@openssh.com"));
        assert!(got.post_quantum());
        for kex in [
            "sntrup761x25519-sha512",
            "sntrup761x25519-sha512@openssh.com",
        ] {
            let line = format!("debug1: kex: algorithm: {kex}");
            assert!(
                read(&[&line, sending[0]])
                    .expect("negotiated")
                    .post_quantum()
            );
        }

        // Not yet at the destination, or nothing negotiated by this run.
        assert_eq!(read(&jump), None);
        assert_eq!(
            read(&["debug1: auto-mux: Trying existing master", sending[0]]),
            None
        );
        // What the remote side prints is not SSH's debug output.
        assert_eq!(
            read(&["kex: algorithm: mlkem768x25519-sha256", sending[0]]),
            None
        );
    }

    /// `-v` goes before the destination, after everything `command` gives.
    #[test]
    fn the_link_command_only_adds_v() {
        let remote = Remote {
            destination: "devbox".into(),
            dream: Some("dream".into()),
            ..Remote::default()
        };
        let plain = command("ssh", &remote, Mode::Batch).expect("argv");
        let link = link_command("ssh", &remote).expect("argv");
        assert_eq!(link[..6], ["ssh", "-T", "-a", "-x", "-o", "BatchMode=yes"]);
        assert_eq!(link[6..], ["-v", "--", "devbox", "dream bridge --stdio"]);
        assert_eq!(link.len(), plain.len() + 1);
    }

    /// The quiet look asks nothing and gives up soon, and a destination
    /// that would be read as an option is refused as everywhere else.
    #[test]
    fn a_probe_asks_nothing_and_names_what_does_not_resolve() {
        assert_eq!(
            probe_command("ssh", "me@devbox").expect("argv"),
            [
                "ssh",
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=5",
                "--",
                "me@devbox",
                "true"
            ]
        );
        assert!(probe_command("ssh", "-oProxyCommand=x").is_err());
        assert_eq!(
            unresolved(
                "ssh: Could not resolve hostname no-such.invalid: nodename nor servname provided, or not known\n"
            )
            .as_deref(),
            Some(
                "Could not resolve hostname no-such.invalid: nodename nor servname provided, or not known"
            )
        );
        // Anything else is for the visible first connection.
        assert_eq!(
            unresolved("me@devbox: Permission denied (publickey).\n"),
            None
        );
        assert_eq!(unresolved("Host key verification failed.\n"), None);
        assert_eq!(unresolved(""), None);
    }

    fn remote(destination: &str) -> Remote {
        Remote {
            destination: destination.into(),
            ..Remote::default()
        }
    }

    /// A desktop install links `dream` into `~/.local/bin`, which a
    /// command run over SSH does not have on its `PATH`.
    #[test]
    #[cfg(unix)]
    fn dream_is_found_in_the_home_bin_when_the_path_lacks_it() {
        use std::os::unix::fs::PermissionsExt;
        let home = std::env::temp_dir().join(format!("dreamer-find-{}", std::process::id()));
        let bin = home.join(".local/bin");
        std::fs::create_dir_all(&bin).expect("bin");
        let run = |home: &std::path::Path| {
            std::process::Command::new("/bin/sh")
                .args(["-c", FIND_DREAM, "sh", "bridge"])
                .env_clear()
                .env("HOME", home)
                .env("PATH", "/usr/bin:/bin")
                .output()
                .expect("sh")
        };
        let none = run(&home);
        assert_eq!(none.status.code(), Some(127), "{none:?}");
        assert!(String::from_utf8_lossy(&none.stderr).contains("dream: not found"));
        std::fs::write(bin.join("dream"), "#!/bin/sh\necho \"found $1\"\n").expect("dream");
        std::fs::set_permissions(bin.join("dream"), std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
        let found = run(&home);
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(String::from_utf8_lossy(&found.stdout), "found bridge\n");
    }

    #[test]
    fn the_argv_has_no_pty_no_forwarding_and_ends_options_before_the_host() {
        assert_eq!(
            command("ssh", &remote("devbox"), Mode::Interactive).expect("argv"),
            [
                "ssh",
                "-T",
                "-a",
                "-x",
                "--",
                "devbox",
                r#"sh -c 'for d in "$HOME/.local/share/dreamer/current/bin/dream" "$(command -v dream)" "$HOME/.local/bin/dream"; do [ -x "$d" ] && exec "$d" "$@"; done; echo "dream: not found" >&2; exit 127' sh bridge --stdio"#
            ]
        );
        assert_eq!(
            command("/usr/bin/ssh", &remote("me@devbox"), Mode::Batch).expect("argv"),
            [
                "/usr/bin/ssh",
                "-T",
                "-a",
                "-x",
                "-o",
                "BatchMode=yes",
                "--",
                "me@devbox",
                r#"sh -c 'for d in "$HOME/.local/share/dreamer/current/bin/dream" "$(command -v dream)" "$HOME/.local/bin/dream"; do [ -x "$d" ] && exec "$d" "$@"; done; echo "dream: not found" >&2; exit 127' sh bridge --stdio"#
            ]
        );
    }

    #[test]
    fn scripts_run_under_sh_with_quoted_arguments() {
        assert_eq!(
            script_command(
                "ssh",
                "devbox",
                "echo \"$1\"",
                &["a b", "it's"],
                Mode::Batch
            )
            .expect("argv"),
            [
                "ssh",
                "-T",
                "-a",
                "-x",
                "-o",
                "BatchMode=yes",
                "--",
                "devbox",
                r#"sh -c 'echo "$1"' sh 'a b' 'it'\''s'"#
            ]
        );
        assert!(script_command("ssh", "-oX", "true", &[], Mode::Batch).is_err());
    }

    #[test]
    fn destinations_that_could_be_options_are_refused() {
        for d in ["", "-oProxyCommand=sh", "-F/tmp/x", "dev box", "dev\nbox"] {
            assert!(
                matches!(
                    command("ssh", &remote(d), Mode::Batch),
                    Err(SshError::BadDestination(_))
                ),
                "{d:?}"
            );
        }
        assert!(command("ssh", &remote("ssh://me@devbox:2222"), Mode::Batch).is_ok());
    }

    #[test]
    fn remote_words_are_quoted_for_the_remote_shell() {
        let r = Remote {
            destination: "devbox".into(),
            dream: Some("~/.local/bin/dream".into()),
            tmux: Some("/opt/my tmux/bin/tmux".into()),
            tmux_socket: Some("it's $(x);`y`".into()),
            tmux_socket_path: None,
        };
        assert_eq!(
            remote_command(&r).expect("command"),
            r"~/.local/bin/dream bridge --stdio --tmux '/opt/my tmux/bin/tmux' --tmux-socket 'it'\''s $(x);`y`'"
        );
        assert_eq!(program("~/").expect("word"), "'~/'");
        assert_eq!(program("~/a b").expect("word"), "~/'a b'");
        assert_eq!(program("/usr/bin/dream").expect("word"), "/usr/bin/dream");
    }

    #[test]
    fn control_characters_in_remote_words_are_refused() {
        let r = Remote {
            destination: "devbox".into(),
            tmux_socket: Some("a\nb".into()),
            ..Remote::default()
        };
        assert!(matches!(remote_command(&r), Err(SshError::BadWord(_))));
    }
}
