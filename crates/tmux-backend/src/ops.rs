//! Typed tmux operations. Callers name panes, windows, and
//! sessions by id and pass exact argument vectors; command strings are
//! built only here, through the single encoder.

use std::time::Duration;

use domain::{TmuxPaneId, TmuxSessionId, TmuxWindowId};

use crate::command::{Batch, TmuxCommand};
use crate::connection::{CommandError, Connection};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    /// Side by side (`split-window -h`).
    Horizontal,
    /// One above the other (`split-window -v`).
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Cells(u32),
    Percent(u32),
}

/// What the program of a new pane is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Launch {
    /// Exact argv; empty means the default shell.
    pub argv: Vec<String>,
    pub cwd: Option<String>,
    /// Environment for the new pane's program (`-e NAME=VALUE`).
    pub env: Vec<(String, String)>,
    /// Create a window or pane without making it current (`-d`), so
    /// attached clients keep what they are looking at.
    pub background: bool,
}

fn pane(p: TmuxPaneId) -> String {
    format!("%{}", p.0)
}

fn window(w: TmuxWindowId) -> String {
    format!("@{}", w.0)
}

fn session(s: TmuxSessionId) -> String {
    format!("${}", s.0)
}

fn first_line(r: &tmux_protocol::Response) -> String {
    r.body
        .first()
        .map(|l| String::from_utf8_lossy(l).into_owned())
        .unwrap_or_default()
}

/// tmux's message for a failed command, for reports.
pub fn failure_message(e: &CommandError) -> String {
    match e {
        CommandError::Failed { response, .. } => {
            let text = response
                .body
                .iter()
                .map(|l| String::from_utf8_lossy(l).into_owned())
                .collect::<Vec<_>>()
                .join(" ");
            if text.is_empty() {
                "tmux refused the command".into()
            } else {
                text
            }
        }
        other => other.to_string(),
    }
}

/// Split `target`; the new pane becomes active, as in tmux, unless the
/// launch is in the background. Returns its id.
pub async fn split_pane(
    conn: &Connection,
    target: TmuxPaneId,
    split: Split,
    size: Option<Size>,
    launch: &Launch,
) -> Result<TmuxPaneId, CommandError> {
    let mut cmd = TmuxCommand::new("split-window").flag(match split {
        Split::Horizontal => "-h",
        Split::Vertical => "-v",
    });
    if launch.background {
        cmd = cmd.flag("-d");
    }
    let cmd = cmd
        .flag("-P")
        .opt_format("-F", "#{pane_id}")
        .opt("-t", pane(target));
    let cmd = with_launch(with_size(cmd, size), launch);
    new_pane_id(conn.execute(cmd).await?)
}

/// Split the whole window of pane `target` (`split-window -f`): the new
/// pane spans the window's full height (left or right) or width (top or
/// bottom) on `side`, taking `size` of it. Focus stays where it was.
/// Returns the new pane.
pub async fn split_full(
    conn: &Connection,
    target: TmuxPaneId,
    side: Side,
    size: Option<Size>,
    launch: &Launch,
) -> Result<TmuxPaneId, CommandError> {
    let cmd = TmuxCommand::new("split-window").flag("-d").flag("-f");
    let cmd = side_flags(cmd, side)
        .flag("-P")
        .opt_format("-F", "#{pane_id}")
        .opt("-t", pane(target));
    let cmd = with_launch(with_size(cmd, size), launch);
    new_pane_id(conn.execute(cmd).await?)
}

fn side_flags(cmd: TmuxCommand, side: Side) -> TmuxCommand {
    match side {
        Side::Bottom => cmd.flag("-v"),
        Side::Top => cmd.flag("-v").flag("-b"),
        Side::Right => cmd.flag("-h"),
        Side::Left => cmd.flag("-h").flag("-b"),
    }
}

fn with_size(cmd: TmuxCommand, size: Option<Size>) -> TmuxCommand {
    match size {
        Some(Size::Cells(c)) => cmd.opt("-l", c.to_string()),
        Some(Size::Percent(p)) => cmd.opt("-l", format!("{p}%")),
        None => cmd,
    }
}

fn with_launch(mut cmd: TmuxCommand, launch: &Launch) -> TmuxCommand {
    if let Some(cwd) = &launch.cwd {
        cmd = cmd.opt("-c", cwd.clone());
    }
    for (k, v) in &launch.env {
        cmd = cmd.opt("-e", format!("{k}={v}"));
    }
    // One argument would go through `sh -c`; wrapping it keeps argv exact.
    let argv: Vec<String> = match launch.argv.as_slice() {
        [] => Vec::new(),
        [one] => vec!["/usr/bin/env".into(), one.clone()],
        many => many.to_vec(),
    };
    for a in argv {
        cmd = cmd.arg(a);
    }
    cmd
}

fn new_pane_id(r: Vec<tmux_protocol::Response>) -> Result<TmuxPaneId, CommandError> {
    let line = r.first().map(first_line).unwrap_or_default();
    line.strip_prefix('%')
        .and_then(|n| n.parse().ok())
        .map(TmuxPaneId)
        .ok_or(CommandError::Closed)
}

/// Whether tmux has the pane (a dead pane kept with `remain-on-exit`
/// counts). An error when tmux did not answer.
pub async fn pane_exists(conn: &Connection, target: TmuxPaneId) -> Result<bool, CommandError> {
    let asked = conn
        .execute(
            // `display-message` answers for a target it cannot find.
            TmuxCommand::new("list-panes")
                .opt("-t", pane(target))
                .opt_format("-F", "#{pane_id}"),
        )
        .await;
    match asked {
        Ok(_) => Ok(true),
        Err(CommandError::Failed { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

/// The process id of the program running in a pane.
pub async fn pane_pid(conn: &Connection, target: TmuxPaneId) -> Result<u32, CommandError> {
    let r = conn
        .execute(
            TmuxCommand::new("display-message")
                .flag("-p")
                .opt("-t", pane(target))
                .opt_format("-F", "#{pane_pid}"),
        )
        .await?;
    r.first()
        .map(first_line)
        .and_then(|l| l.trim().parse().ok())
        .ok_or(CommandError::Closed)
}

/// Create a window at the end of a session; returns its first pane.
pub async fn new_window(
    conn: &Connection,
    target: TmuxSessionId,
    name: Option<&str>,
    launch: &Launch,
) -> Result<TmuxPaneId, CommandError> {
    let mut cmd = TmuxCommand::new("new-window").flag("-P");
    if launch.background {
        cmd = cmd.flag("-d");
    }
    let mut cmd = cmd
        .opt_format("-F", "#{pane_id}")
        .opt("-t", format!("{}:", session(target)));
    if let Some(n) = name {
        cmd = cmd.opt("-n", n.to_owned());
    }
    new_pane_id(conn.execute(with_launch(cmd, launch)).await?)
}

/// What a kept pane runs until it is set to stay: it prints nothing and
/// ends by itself, so a pane whose setup never finished does not linger.
const PLACEHOLDER: [&str; 2] = ["sleep", "300"];

/// The step of creating a kept pane that failed.
#[derive(Debug)]
pub enum KeptError {
    /// tmux did not create the pane.
    Create(CommandError),
    /// The pane could not be set to stay after its program exits. The
    /// program was not started and the pane was closed.
    Keep(CommandError),
    /// The pane stays, but tmux did not start the program in it. The pane
    /// was closed.
    Start(CommandError),
}

impl KeptError {
    pub fn error(&self) -> &CommandError {
        match self {
            Self::Create(e) | Self::Keep(e) | Self::Start(e) => e,
        }
    }
}

/// The launch of the placeholder a kept pane starts with.
fn placeholder(launch: &Launch) -> Launch {
    Launch {
        argv: PLACEHOLDER.iter().map(|a| (*a).to_owned()).collect(),
        cwd: launch.cwd.clone(),
        env: Vec::new(),
        background: launch.background,
    }
}

/// Set `target` to stay, with its last output, after its program exits
/// (`remain-on-exit`), then run `launch`'s program in it in place of the
/// placeholder. Both go to tmux as one line, which it runs without doing
/// anything else in between, and the second only if the first worked: the
/// program never runs in a pane that would close under it.
async fn keep_then_start(
    conn: &Connection,
    target: TmuxPaneId,
    launch: &Launch,
) -> Result<(), KeptError> {
    let batch = Batch::new()
        .push(
            TmuxCommand::new("set-option")
                .flag("-p")
                .opt("-t", pane(target))
                .arg("remain-on-exit")
                .arg("on"),
        )
        .push(respawn_command(target, launch));
    let Err(e) = conn.execute(batch).await else {
        return Ok(());
    };
    // Nothing of the job runs in it; do not leave the placeholder behind.
    let _ = kill_pane(conn, target).await;
    Err(match e {
        CommandError::Failed { index, .. } if index > 0 => KeptError::Start(e),
        _ => KeptError::Keep(e),
    })
}

/// [`new_window`] for a program whose pane must stay after it exits, so
/// its output can still be read, however soon it ends. The pane exists and
/// is set to stay before the program starts.
pub async fn new_window_kept(
    conn: &Connection,
    target: TmuxSessionId,
    name: Option<&str>,
    launch: &Launch,
) -> Result<TmuxPaneId, KeptError> {
    let pane = new_window(conn, target, name, &placeholder(launch))
        .await
        .map_err(KeptError::Create)?;
    keep_then_start(conn, pane, launch).await?;
    Ok(pane)
}

/// [`split_pane`] for a program whose pane must stay after it exits; see
/// [`new_window_kept`].
pub async fn split_pane_kept(
    conn: &Connection,
    target: TmuxPaneId,
    split: Split,
    size: Option<Size>,
    launch: &Launch,
) -> Result<TmuxPaneId, KeptError> {
    let pane = split_pane(conn, target, split, size, &placeholder(launch))
        .await
        .map_err(KeptError::Create)?;
    keep_then_start(conn, pane, launch).await?;
    Ok(pane)
}

pub async fn resize_pane(
    conn: &Connection,
    target: TmuxPaneId,
    cols: Option<u32>,
    rows: Option<u32>,
) -> Result<(), CommandError> {
    let mut cmd = TmuxCommand::new("resize-pane").opt("-t", pane(target));
    if let Some(c) = cols {
        cmd = cmd.opt("-x", c.to_string());
    }
    if let Some(r) = rows {
        cmd = cmd.opt("-y", r.to_string());
    }
    conn.execute(cmd).await.map(drop)
}

pub async fn select_pane(conn: &Connection, target: TmuxPaneId) -> Result<(), CommandError> {
    conn.execute(TmuxCommand::new("select-pane").opt("-t", pane(target)))
        .await
        .map(drop)
}

/// Set a pane's title (`select-pane -T`), taken literally.
pub async fn set_pane_title(
    conn: &Connection,
    target: TmuxPaneId,
    title: &str,
) -> Result<(), CommandError> {
    conn.execute(
        TmuxCommand::new("select-pane")
            .opt("-t", pane(target))
            .opt_literal_for_format("-T", title),
    )
    .await
    .map(drop)
}

/// `respawn-pane -k` of `target` with `launch`'s program, directory, and
/// environment.
fn respawn_command(target: TmuxPaneId, launch: &Launch) -> TmuxCommand {
    let cmd = TmuxCommand::new("respawn-pane")
        .flag("-k")
        .opt("-t", pane(target));
    with_launch(cmd, launch)
}

/// Run `launch`'s program in pane `target` in place of the pane's own
/// (`respawn-pane -k`), with its directory and environment; the pane
/// keeps its place in its window.
pub async fn respawn_launch(
    conn: &Connection,
    target: TmuxPaneId,
    launch: &Launch,
) -> Result<(), CommandError> {
    conn.execute(respawn_command(target, launch))
        .await
        .map(drop)
}

/// Run `argv` (exactly, at least two words) in a pane in place of its
/// program (`respawn-pane -k`).
pub async fn respawn_pane(
    conn: &Connection,
    target: TmuxPaneId,
    argv: &[String],
) -> Result<(), CommandError> {
    debug_assert!(argv.len() > 1, "one word would go through sh -c");
    let mut cmd = TmuxCommand::new("respawn-pane")
        .flag("-k")
        .opt("-t", pane(target));
    for a in argv {
        cmd = cmd.arg(a.clone());
    }
    conn.execute(cmd).await.map(drop)
}

pub async fn select_window(conn: &Connection, target: TmuxWindowId) -> Result<(), CommandError> {
    conn.execute(TmuxCommand::new("select-window").opt("-t", window(target)))
        .await
        .map(drop)
}

/// Size a window for this control client (`refresh-client -C @W:CxR`).
/// tmux's `window-size` option still decides how this client's size
/// combines with other clients'.
pub async fn size_window(
    conn: &Connection,
    target: TmuxWindowId,
    cols: u16,
    rows: u16,
) -> Result<(), CommandError> {
    conn.execute(
        TmuxCommand::new("refresh-client").opt("-C", format!("{}:{cols}x{rows}", window(target))),
    )
    .await
    .map(drop)
}

/// Whether a tmux client other than `conn`'s own, attached to one of
/// `sessions` (any session when empty), counts for window sizes: one not
/// flagged `ignore-size`, such as the user's terminal. Only then can tmux
/// size a window from its other clients; with none, clearing a control
/// client's size for a window shrinks it to `default-size`.
pub async fn others_size(
    conn: &Connection,
    sessions: &[TmuxSessionId],
) -> Result<bool, CommandError> {
    let r = conn
        .execute(
            Batch::new()
                .push(
                    TmuxCommand::new("display-message")
                        .flag("-p")
                        .format("#{client_name}"),
                )
                .push(
                    TmuxCommand::new("list-clients")
                        .opt_format("-F", "#{session_id} #{client_flags} #{client_name}"),
                ),
        )
        .await?;
    let me = r.first().map(first_line).unwrap_or_default();
    let lines = r.get(1).map(|r| r.body.clone()).unwrap_or_default();
    Ok(lines.iter().any(|l| {
        let l = String::from_utf8_lossy(l);
        let mut f = l.splitn(3, ' ');
        let (Some(session), Some(flags), Some(name)) = (f.next(), f.next(), f.next()) else {
            return false;
        };
        let of_window = sessions.is_empty()
            || sessions
                .iter()
                .any(|s| session.trim_start_matches('$') == s.0.to_string());
        of_window && name != me && !flags.split(',').any(|f| f == "ignore-size")
    }))
}

/// Stop sizing a window: tmux sizes it from its other clients again
/// (`refresh-client -C @W:` clears this control client's size for it).
pub async fn clear_window_size(
    conn: &Connection,
    target: TmuxWindowId,
) -> Result<(), CommandError> {
    conn.execute(TmuxCommand::new("refresh-client").opt("-C", format!("{}:", window(target))))
        .await
        .map(drop)
}

/// Whether tmux leaves this control client out when sizing windows while
/// another client is attached (`refresh-client -f [!]ignore-size`). A
/// control client that ever sized a window otherwise counts with its own
/// default size even after its window sizes are cleared.
pub async fn set_ignore_size(conn: &Connection, ignore: bool) -> Result<(), CommandError> {
    let flag = if ignore {
        "ignore-size"
    } else {
        "!ignore-size"
    };
    conn.execute(TmuxCommand::new("refresh-client").opt("-f", flag))
        .await
        .map(drop)
}

/// Toggle zoom of the pane's window onto this pane.
pub async fn toggle_zoom(conn: &Connection, target: TmuxPaneId) -> Result<(), CommandError> {
    conn.execute(
        TmuxCommand::new("resize-pane")
            .flag("-Z")
            .opt("-t", pane(target)),
    )
    .await
    .map(drop)
}

pub async fn rename_window(
    conn: &Connection,
    target: TmuxWindowId,
    name: &str,
) -> Result<(), CommandError> {
    conn.execute(
        TmuxCommand::new("rename-window")
            .opt("-t", window(target))
            .literal_for_format(name),
    )
    .await
    .map(drop)
}

pub async fn rename_session(
    conn: &Connection,
    target: TmuxSessionId,
    name: &str,
) -> Result<(), CommandError> {
    conn.execute(
        TmuxCommand::new("rename-session")
            .opt("-t", session(target))
            .literal_for_format(name),
    )
    .await
    .map(drop)
}

/// Bytes per `send-keys -H` command and commands per batch: a batch is
/// one bounded command line (2 KiB of input). tmux runs a line without
/// yielding and takes about 5 µs for each byte sent this way, so every
/// other pane waits for a batch under way: 16 KiB to a line held a
/// keystroke into another pane for 90 ms on a quiet machine and a quarter
/// of a second on a loaded one, all through a large paste. 2 KiB holds it
/// for about 11 ms, and the paste is delivered no slower: the time is
/// tmux's per byte, not the batches'.
const SEND_CHUNK: usize = 256;
const SEND_BATCH: usize = 8;

/// Exact bytes to the pane's program (`send-keys -H`). Large input goes in
/// bounded batches, each acknowledged before the next is sent, so nothing
/// is reordered and no command line grows without bound. Returns the
/// number of batches.
pub async fn send_bytes(
    conn: &Connection,
    target: TmuxPaneId,
    bytes: &[u8],
) -> Result<u32, CommandError> {
    let mut batches = 0u32;
    for block in bytes.chunks(SEND_CHUNK * SEND_BATCH) {
        let mut batch = Batch::new();
        for chunk in block.chunks(SEND_CHUNK) {
            let mut cmd = TmuxCommand::new("send-keys")
                .flag("-H")
                .opt("-t", pane(target));
            for b in chunk {
                cmd = cmd.arg(format!("{b:02x}"));
            }
            batch = batch.push(cmd);
        }
        conn.execute(batch).await?;
        batches += 1;
    }
    Ok(batches)
}

/// tmux key names (`Enter`, `C-c`, `Up`).
pub async fn send_keys(
    conn: &Connection,
    target: TmuxPaneId,
    keys: &[String],
) -> Result<(), CommandError> {
    let mut cmd = TmuxCommand::new("send-keys").opt("-t", pane(target));
    for k in keys {
        cmd = cmd.arg(k.clone());
    }
    conn.execute(cmd).await.map(drop)
}

/// Type `text` into a pane as it stands, with no key names read from it.
pub async fn type_text(
    conn: &Connection,
    target: TmuxPaneId,
    text: &str,
) -> Result<(), CommandError> {
    conn.execute(
        TmuxCommand::new("send-keys")
            .opt("-t", pane(target))
            .flag("-l")
            .arg(text),
    )
    .await
    .map(drop)
}

/// The mode tmux puts a pane in to show a message of its own: the output
/// of `run-shell`, or `'command' returned 1` when a hook's command fails.
pub const VIEW_MODE: &str = "view-mode";

/// How much of a view mode's text is kept to show a person: its last
/// lines, since a failed command's status is the last one, each cut to a
/// length a banner can hold.
pub const VIEW_MODE_LINES: usize = 8;
pub const VIEW_MODE_LINE_CHARS: usize = 200;

/// The end of what a view mode shows ([`VIEW_MODE_LINES`] lines of at
/// most [`VIEW_MODE_LINE_CHARS`] characters), from all its lines.
pub fn view_mode_excerpt(lines: &[String]) -> Vec<String> {
    lines[lines.len().saturating_sub(VIEW_MODE_LINES)..]
        .iter()
        .map(|l| match l.char_indices().nth(VIEW_MODE_LINE_CHARS) {
            Some((at, _)) => format!("{}…", &l[..at]),
            None => l.clone(),
        })
        .collect()
}

/// The lines a mode's screen shows, without the empty ones.
fn mode_lines(r: &tmux_protocol::Response) -> Vec<String> {
    r.body
        .iter()
        .map(|l| String::from_utf8_lossy(l).trim_end().to_owned())
        .filter(|l| !l.is_empty())
        .collect()
}

fn capture_mode(target: TmuxPaneId) -> TmuxCommand {
    TmuxCommand::new("capture-pane")
        .flag("-p")
        .flag("-M")
        .opt("-t", pane(target))
}

fn mode_of(target: TmuxPaneId) -> TmuxCommand {
    TmuxCommand::new("display-message")
        .flag("-p")
        .opt("-t", pane(target))
        .format("#{pane_mode}")
}

/// What tmux shows in the view mode of each of `panes`: the lines that
/// are not empty, or `None` for a pane that is not in view mode (any
/// more). Read in one batch, each pane's mode with its text, so that the
/// text is never the program's screen taken for the mode's.
pub async fn view_mode_text(
    conn: &Connection,
    panes: &[TmuxPaneId],
) -> Result<Vec<Option<Vec<String>>>, CommandError> {
    if panes.is_empty() {
        return Ok(Vec::new());
    }
    let batch = panes.iter().fold(Batch::new(), |b, p| {
        b.push(mode_of(*p)).push(capture_mode(*p))
    });
    let r = match conn.execute(batch).await {
        Ok(r) => r,
        // A pane closed meanwhile: its command fails, and so the batch.
        Err(CommandError::Failed { .. }) => return Ok(vec![None; panes.len()]),
        Err(e) => return Err(e),
    };
    Ok(r.chunks(2)
        .map(|pair| match pair {
            [mode, text] if first_line(mode) == VIEW_MODE => Some(mode_lines(text)),
            _ => None,
        })
        .collect())
}

/// Leave tmux's view mode on a pane, if the pane is in it, so that what
/// is sent next reaches the pane's program: tmux gives a pane's keys to
/// its mode, and a Dreamer view draws the program's screen, not the
/// mode's. Returns the lines tmux was showing there, or `None` for a pane
/// that was not in view mode. Any other mode (copy mode, a chooser) was
/// started by someone and is left alone, as is one beneath the view mode.
pub async fn leave_view_mode(
    conn: &Connection,
    target: TmuxPaneId,
) -> Result<Option<Vec<String>>, CommandError> {
    let mode = conn.execute(mode_of(target)).await?;
    if mode.first().map(first_line).as_deref() != Some(VIEW_MODE) {
        return Ok(None);
    }
    // The mode can end between these commands (another client's `q`):
    // tmux then refuses them, and there is nothing left to leave.
    let gone = |r: Result<Vec<tmux_protocol::Response>, CommandError>| match r {
        Err(CommandError::Failed { .. }) => Ok(None),
        other => other.map(Some),
    };
    let shown = gone(conn.execute(capture_mode(target)).await)?
        .and_then(|r| r.first().map(mode_lines))
        .unwrap_or_default();
    gone(
        conn.execute(
            TmuxCommand::new("send-keys")
                .flag("-X")
                .opt("-t", pane(target))
                .arg("cancel"),
        )
        .await,
    )?;
    Ok(Some(shown))
}

/// Move a pane into window `target`, beside that window's active pane.
/// Focus stays where it was. A window left with no panes closes.
pub async fn join_pane(
    conn: &Connection,
    source: TmuxPaneId,
    target: TmuxWindowId,
) -> Result<(), CommandError> {
    conn.execute(
        TmuxCommand::new("join-pane")
            .flag("-d")
            .opt("-s", pane(source))
            .opt("-t", window(target)),
    )
    .await
    .map(drop)
}

/// Move a pane into a new window of its own in the same session, named
/// `name`. Focus stays where it was. A pane already alone in its window
/// keeps that window, renamed (tmux prints nothing then, so the caller
/// reads the result back rather than parsing it).
pub async fn break_pane(
    conn: &Connection,
    source: TmuxPaneId,
    name: &str,
) -> Result<(), CommandError> {
    conn.execute(
        TmuxCommand::new("break-pane")
            .flag("-d")
            .opt("-s", pane(source))
            .opt("-n", name.to_owned()),
    )
    .await
    .map(drop)
}

pub async fn kill_pane(conn: &Connection, target: TmuxPaneId) -> Result<(), CommandError> {
    conn.execute(TmuxCommand::new("kill-pane").opt("-t", pane(target)))
        .await
        .map(drop)
}

pub async fn kill_window(conn: &Connection, target: TmuxWindowId) -> Result<(), CommandError> {
    conn.execute(TmuxCommand::new("kill-window").opt("-t", window(target)))
        .await
        .map(drop)
}

/// Whether the pane's window is zoomed.
pub async fn window_zoomed(conn: &Connection, target: TmuxWindowId) -> Result<bool, CommandError> {
    let r = conn
        .execute(
            TmuxCommand::new("display-message")
                .flag("-p")
                .opt("-t", window(target))
                .format("#{window_zoomed_flag}"),
        )
        .await?;
    Ok(r.first().map(first_line).as_deref() == Some("1"))
}

/// The pane user option that makes a pane a placeholder for a surface the
/// desktop draws over its rectangle instead of the terminal: `web:<URL>`
/// for a web page. It lives in tmux, so the pane keeps its page across
/// daemon and desktop restarts.
pub const SURFACE: &str = "@dreamer_surface";

/// The pane user option that makes a pane a pinned pane: the pin's name
/// from the settings. It lives in tmux, so a restarted daemon finds every
/// pinned pane again from the inventory.
pub const PIN: &str = "@dreamer_pin";

/// The pane user option that makes a pane a view pane: the app instance
/// and view it shows, as `INSTANCE/VIEW` (`VIEW` empty for the main view).
pub const VIEW: &str = "@dreamer_view";

/// The window user option that holds the window's pin state: which pins
/// were added, hidden, or resized by the user in it.
pub const WINDOW_PINS: &str = "@dreamer_pins";

/// The window user option that holds the sizes a window's other panes had
/// when a pin was hidden in it, so showing the pin puts them back:
/// `PIN|%ID:COLSxROWS,...` entries joined by `;`.
pub const WINDOW_PIN_SIZES: &str = "@dreamer_pin_sizes";

/// A web pane's page scroll position as the desktop last reported it, in
/// CSS pixels: `X Y`.
pub const WEB_SCROLL: &str = "@dreamer_web_scroll";

pub use workspace_config::browser::{WEB_URL_MAX, web_address, web_url_allowed};

/// The scroll position in a [`WEB_SCROLL`] value.
pub fn web_scroll(value: &str) -> Option<(i32, i32)> {
    let (x, y) = value.trim().split_once(' ')?;
    Some((x.parse().ok()?, y.parse().ok()?))
}

/// The URL of a web pane's surface option, if it is one and its URL is one
/// a web pane may show (see [`web_url_allowed`]).
pub fn web_surface(surface: &str) -> Option<&str> {
    surface
        .strip_prefix("web:")
        .filter(|url| web_url_allowed(url))
}

/// Which side of a window a pane spans ([`split_full`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Bottom,
    Top,
    Right,
    Left,
}

/// The session an older Dreamer kept hidden harness drawers in. The
/// drawer is gone; the daemon moves what such a session still holds into
/// ordinary windows when it connects ([`retired_drawer_panes`]).
pub const RETIRED_DRAWER_HOLDING: &str = "_dreamer_drawers";

/// The pane user option that marked a session's harness drawer for an
/// older Dreamer: the session id (`$N`).
pub const RETIRED_DRAWER_FOR: &str = "@dreamer_drawer_for";

/// The pane user options an older Dreamer set on a harness drawer pane.
pub const RETIRED_DRAWER_OPTIONS: [&str; 3] = [
    RETIRED_DRAWER_FOR,
    "@dreamer_drawer_return",
    "@dreamer_drawer_harness",
];

/// The panes an older Dreamer marked as harness drawers, each with the
/// session it was the drawer of when that option still reads as one.
pub async fn retired_drawer_panes(
    conn: &Connection,
) -> Result<Vec<(TmuxPaneId, Option<TmuxSessionId>)>, CommandError> {
    let r = conn
        .execute(
            TmuxCommand::new("list-panes")
                .flag("-a")
                .opt_format("-F", format!("#{{pane_id}} #{{{RETIRED_DRAWER_FOR}}}")),
        )
        .await?;
    let lines = r.first().map(|r| r.body.as_slice()).unwrap_or_default();
    Ok(lines
        .iter()
        .filter_map(|line| {
            let line = String::from_utf8_lossy(line);
            let (p, s) = line.split_once(' ')?;
            let s = s.trim();
            if s.is_empty() {
                return None;
            }
            let p = p.strip_prefix('%')?.parse().ok()?;
            let s = s.strip_prefix('$').and_then(|n| n.parse().ok());
            Some((TmuxPaneId(p), s.map(TmuxSessionId)))
        })
        .collect())
}

/// Move a pane into a new window at the end of session `target`, named
/// `name`. Focus stays where it was.
pub async fn break_pane_to(
    conn: &Connection,
    source: TmuxPaneId,
    target: TmuxSessionId,
    name: &str,
) -> Result<(), CommandError> {
    conn.execute(
        TmuxCommand::new("break-pane")
            .flag("-d")
            .opt("-s", pane(source))
            .opt("-t", format!("{}:", session(target)))
            .opt("-n", name.to_owned()),
    )
    .await
    .map(drop)
}

/// Create a detached session named `name` (tmux names it when `None`);
/// returns it and its first pane.
pub async fn new_session(
    conn: &Connection,
    name: Option<&str>,
    launch: &Launch,
) -> Result<(TmuxSessionId, TmuxPaneId), CommandError> {
    let mut cmd = TmuxCommand::new("new-session")
        .flag("-d")
        .flag("-P")
        .opt_format("-F", "#{session_id} #{pane_id}");
    if let Some(name) = name {
        cmd = cmd.opt("-s", name.to_owned());
    }
    if let Some(cwd) = &launch.cwd {
        cmd = cmd.opt("-c", cwd.clone());
    }
    for (k, v) in &launch.env {
        cmd = cmd.opt("-e", format!("{k}={v}"));
    }
    // One argument would go through `sh -c`; wrapping it keeps argv exact.
    let argv: Vec<String> = match launch.argv.as_slice() {
        [] => Vec::new(),
        [one] => vec!["/usr/bin/env".into(), one.clone()],
        many => many.to_vec(),
    };
    for a in argv {
        cmd = cmd.arg(a);
    }
    let r = conn.execute(cmd).await?;
    let line = r.first().map(first_line).unwrap_or_default();
    let (s, p) = line.split_once(' ').ok_or(CommandError::Closed)?;
    let s = s.strip_prefix('$').and_then(|n| n.parse().ok());
    let p = p.strip_prefix('%').and_then(|n| n.parse().ok());
    match (s, p) {
        (Some(s), Some(p)) => Ok((TmuxSessionId(s), TmuxPaneId(p))),
        _ => Err(CommandError::Closed),
    }
}

/// Set a user option (`@name`) on a pane; an empty value unsets it.
pub async fn set_pane_option(
    conn: &Connection,
    target: TmuxPaneId,
    name: &'static str,
    value: &str,
) -> Result<(), CommandError> {
    debug_assert!(name.starts_with('@'));
    let cmd = TmuxCommand::new("set-option")
        .flag("-p")
        .opt("-t", pane(target));
    let cmd = if value.is_empty() {
        cmd.flag("-u").arg(name)
    } else {
        cmd.arg(name).arg(value.to_owned())
    };
    conn.execute(cmd).await.map(drop)
}

/// A pane's user option (`@name`); empty when unset.
pub async fn pane_option(
    conn: &Connection,
    target: TmuxPaneId,
    name: &'static str,
) -> Result<String, CommandError> {
    debug_assert!(name.starts_with('@'));
    let r = conn
        .execute(
            TmuxCommand::new("display-message")
                .flag("-p")
                .opt("-t", pane(target))
                .format(format!("#{{{name}}}")),
        )
        .await?;
    Ok(r.first().map(first_line).unwrap_or_default())
}

/// Set a user option (`@name`) on a window; an empty value unsets it.
pub async fn set_window_option(
    conn: &Connection,
    target: TmuxWindowId,
    name: &'static str,
    value: &str,
) -> Result<(), CommandError> {
    debug_assert!(name.starts_with('@'));
    let cmd = TmuxCommand::new("set-option")
        .flag("-w")
        .opt("-t", window(target));
    let cmd = if value.is_empty() {
        cmd.flag("-u").arg(name)
    } else {
        cmd.arg(name).arg(value.to_owned())
    };
    conn.execute(cmd).await.map(drop)
}

/// A window's user option (`@name`); empty when unset.
pub async fn window_option(
    conn: &Connection,
    target: TmuxWindowId,
    name: &'static str,
) -> Result<String, CommandError> {
    debug_assert!(name.starts_with('@'));
    let r = conn
        .execute(
            TmuxCommand::new("display-message")
                .flag("-p")
                .opt("-t", window(target))
                .format(format!("#{{{name}}}")),
        )
        .await?;
    Ok(r.first().map(first_line).unwrap_or_default())
}

/// Set a global user option (`@name`) of the tmux server; an empty value
/// unsets it.
pub async fn set_global_option(
    conn: &Connection,
    name: &'static str,
    value: &str,
) -> Result<(), CommandError> {
    debug_assert!(name.starts_with('@'));
    let cmd = TmuxCommand::new("set-option").flag("-g");
    let cmd = if value.is_empty() {
        cmd.flag("-u").arg(name)
    } else {
        cmd.arg(name).arg(value.to_owned())
    };
    conn.execute(cmd).await.map(drop)
}

/// A global user option (`@name`) of the tmux server; empty when unset.
pub async fn global_option(conn: &Connection, name: &'static str) -> Result<String, CommandError> {
    debug_assert!(name.starts_with('@'));
    let r = conn
        .execute(
            TmuxCommand::new("show-options")
                .flag("-g")
                .flag("-v")
                .flag("-q")
                .arg(name),
        )
        .await?;
    Ok(r.first().map(first_line).unwrap_or_default())
}

/// The working directory of the program in a pane, when tmux can tell.
pub async fn pane_current_path(
    conn: &Connection,
    target: TmuxPaneId,
) -> Result<Option<String>, CommandError> {
    let r = conn
        .execute(
            TmuxCommand::new("display-message")
                .flag("-p")
                .opt("-t", pane(target))
                .format("#{pane_current_path}"),
        )
        .await?;
    Ok(r.first().map(first_line).filter(|p| !p.is_empty()))
}

/// The tmux options that decide how a person's keys reach tmux and how
/// copy mode looks, as tmux reports them. Read only; never changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyOptions {
    /// `prefix`, as a tmux key name (`C-b`), or `None`.
    pub prefix: String,
    /// `prefix2`, as a tmux key name, or `None`.
    pub prefix2: String,
    /// `mode-keys`: `vi` or `emacs`.
    pub mode_keys: String,
    /// `mode-style`, as tmux reports it (`bg=yellow,fg=black`).
    pub mode_style: String,
    /// The keys of the prefix table whose bindings ask a question first
    /// (`command-prompt`, `confirm-before`), as tmux names them.
    pub asking: Vec<String>,
    /// The keys of the prefix table bound to the everyday commands, in
    /// the table's order: each key as tmux names it, and what it does
    /// (see [`everyday`]). A key the user bound to one of them is here
    /// under the user's key; a key the user unbound is not here.
    pub everyday: Vec<(String, &'static str)>,
    /// The keys bound without a prefix, as tmux names them: those of the
    /// `root` table, or of the table a session's `key-table` names in its
    /// place. Mouse keys and `Any` are left out. tmux's defaults bind
    /// none.
    pub root: Vec<String>,
    /// The keys of the prefix table whose whole binding selects a window
    /// of the session, in the table's order: each key as tmux names it,
    /// and which window (see [`WindowKey`]).
    pub windows: Vec<(String, WindowKey)>,
    /// `status-position`: `top` or `bottom`, where tmux has its status
    /// line and asks a binding's question.
    pub status_position: String,
}

/// The window a key of the prefix table selects, when that is all its
/// binding does. A client that lists the windows of several sessions
/// together numbers them along its list, and answers these keys from the
/// list: tmux counts a session's windows only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKey {
    /// `select-window -t :=N` (tmux's `0` to `9`), or `-t :N`.
    Index(u32),
    /// `next-window`.
    Next,
    /// `previous-window`.
    Previous,
}

fn show_global(name: &'static str, window: bool) -> TmuxCommand {
    let cmd = TmuxCommand::new("show-options").flag("-g");
    let cmd = if window { cmd.flag("-w") } else { cmd };
    cmd.flag("-q").flag("-v").arg(name)
}

/// Read the global `prefix`, `prefix2`, `mode-keys`, `mode-style`, and
/// `status-position`, and which keys the prefix table asks with and the
/// default tables bind.
pub async fn key_options(conn: &Connection) -> Result<KeyOptions, CommandError> {
    let r = conn
        .execute(
            Batch::new()
                .push(show_global("prefix", false))
                .push(show_global("prefix2", false))
                .push(show_global("mode-keys", true))
                .push(show_global("mode-style", true))
                .push(TmuxCommand::new("list-keys").opt("-T", "prefix"))
                .push(show_global("status-position", false)),
        )
        .await?;
    let line = |i: usize| r.get(i).map(first_line).unwrap_or_default();
    let keys = || {
        r.get(4)
            .into_iter()
            .flat_map(|r| r.body.iter())
            .map(|l| String::from_utf8_lossy(l))
    };
    let asking = keys()
        .filter_map(|l| {
            matches!(binding(&l), Binding::Asks(_))
                .then(|| bound_key(&l))
                .flatten()
        })
        .collect();
    let everyday = keys()
        .filter_map(|l| {
            let (key, command) = bound(&l)?;
            Some((key, everyday(&command)?))
        })
        .collect();
    let windows = keys()
        .filter_map(|l| {
            let (key, command) = bound(&l)?;
            Some((key, window_key(&command)?))
        })
        .collect();
    let root = default_table_keys(conn).await;
    Ok(KeyOptions {
        prefix: line(0),
        prefix2: line(1),
        mode_keys: line(2),
        mode_style: line(3),
        asking,
        everyday,
        root,
        windows,
        status_position: line(5),
    })
}

/// The keyboard keys bound in the tables keys are looked up in without a
/// prefix: `root`, or what a session's `key-table` names in its place.
/// Empty when tmux cannot say.
async fn default_table_keys(conn: &Connection) -> Vec<String> {
    let lines = |r: Result<Vec<tmux_protocol::Response>, CommandError>| -> Vec<String> {
        r.ok()
            .and_then(|r| r.into_iter().next())
            .map(|r| {
                r.body
                    .iter()
                    .map(|l| String::from_utf8_lossy(l).into_owned())
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut tables = lines(
        conn.execute(TmuxCommand::new("list-sessions").opt_format("-F", "#{key-table}"))
            .await,
    );
    tables.retain(|t| !t.is_empty());
    tables.sort();
    tables.dedup();
    if tables.is_empty() {
        tables.push("root".into());
    }
    let mut keys = Vec::new();
    for table in tables {
        let listed = lines(
            conn.execute(TmuxCommand::new("list-keys").opt("-T", table))
                .await,
        );
        for key in listed.iter().filter_map(|l| bound_key(l)) {
            if !is_mouse_key(&key) && key != "Any" && !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

/// Whether a tmux key name is a mouse key (`MouseDown1Pane`,
/// `M-WheelUpStatus`, `DoubleClick1Pane`), whatever its modifiers.
fn is_mouse_key(name: &str) -> bool {
    let mut base = name;
    while let Some(rest) = ["C-", "M-", "S-"].iter().find_map(|m| base.strip_prefix(m)) {
        if rest.is_empty() {
            break;
        }
        base = rest;
    }
    [
        "Mouse",
        "Wheel",
        "SecondClick",
        "DoubleClick",
        "TripleClick",
    ]
    .iter()
    .any(|m| base.starts_with(m))
}

/// One of tmux's paste buffers, without its text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BufferInfo {
    pub name: String,
    /// Bytes.
    pub size: u64,
    /// The start of the text, with control characters escaped by tmux.
    pub sample: String,
}

/// tmux's paste buffers, newest first.
pub async fn list_buffers(conn: &Connection) -> Result<Vec<BufferInfo>, CommandError> {
    // Two lists in one non-yielding batch, line for line: tmux may print
    // a control character in a format as `_`, so no field separator
    // other than the line itself is safe for names and samples.
    let list = |format: &'static str| TmuxCommand::new("list-buffers").opt_format("-F", format);
    let r = conn
        .execute(
            Batch::new()
                .push(list("#{buffer_size} #{buffer_name}"))
                .push(list("#{buffer_sample}")),
        )
        .await?;
    let lines = |i: usize| {
        r.get(i)
            .map(|r| {
                r.body
                    .iter()
                    .map(|l| String::from_utf8_lossy(l).into_owned())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let samples = lines(1);
    Ok(lines(0)
        .into_iter()
        .zip(samples.into_iter().chain(std::iter::repeat(String::new())))
        .filter_map(|(head, sample)| {
            let (size, name) = head.split_once(' ')?;
            Some(BufferInfo {
                name: name.to_owned(),
                size: size.parse().ok()?,
                sample,
            })
        })
        .collect())
}

/// What a key typed after the prefix left behind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrefixOutcome {
    /// A mode the binding put the pane in (`copy-mode`, `tree-mode`, ...)
    /// and that was cancelled again: tmux draws modes only for ordinary
    /// clients, so a Dreamer view would not show it.
    pub mode_cancelled: Option<String>,
    /// The binding asks a question first, and no answer was given: the
    /// key was not typed. Ask, then call again with the answer.
    pub prompt: Option<Prompt>,
    /// The binding makes something Dreamer does not draw (a tmux menu or
    /// popup, a floating pane): the key was not typed. What it is, for a
    /// notice ("a tmux menu").
    pub unsupported: Option<String>,
    /// What tmux said while the binding ran (a `display-message`, or why
    /// a command typed at the prompt was refused).
    pub message: Option<String>,
    /// The key table the next key is looked up in, when the binding left
    /// the client in one (`switch-client -T`, or a repeating binding,
    /// which keeps its table). `None` in the session's default table.
    pub table: Option<String>,
    /// The binding repeats (`bind-key -r`): for this long, further keys
    /// are looked up in [`Self::table`] and the repeating ones run.
    pub repeat: Option<Duration>,
    /// The key has no binding where it was looked up, and was not typed:
    /// it is the program's.
    pub unbound: bool,
    /// The active pane of the session's window once the binding ran,
    /// while the client is still on the session it was typed on.
    pub active: Option<TmuxPaneId>,
}

/// Where a key is looked up when it is typed (see [`typed_key`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyTable<'a> {
    /// The key table: `root` for the session's default table, or a table
    /// a binding switched to. `None` types the prefix first.
    pub table: Option<&'a str>,
    /// The key follows a repeating binding within its time: one that
    /// does not repeat in `table` is looked up in the default table, as
    /// tmux does.
    pub repeating: bool,
}

/// What a binding asks before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptKind {
    /// A line of text (`command-prompt`).
    Text,
    /// One key press (`command-prompt -1` or `-k`).
    Key,
    /// Yes or no (`confirm-before`).
    Confirm,
}

/// The question of a prefix binding: tmux's own prompt, for Dreamer to
/// ask in its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub kind: PromptKind,
    /// The prompt's text, formats expanded for the pane.
    pub label: String,
    /// The text the prompt starts with, formats expanded for the pane.
    pub initial: String,
}

/// What a prefix binding does, as far as typing its key goes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Binding {
    /// Runs at once.
    Plain,
    /// Asks first. The label and the initial text are as bound: formats
    /// not yet expanded.
    Asks(Prompt),
    /// Draws what only an ordinary client shows, or what Dreamer does not
    /// lay out: what that is ("a tmux menu").
    Unsupported(String),
}

/// Split a line of tmux command syntax, as `list-keys` prints it, into
/// its words: double quotes (with `\` escapes), single quotes, `{ ... }`
/// (one word, the braces dropped), and `\` before a character.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            ' ' | '\t' => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            '\\' => {
                if let Some(n) = it.next() {
                    cur.push(n);
                    has = true;
                }
            }
            '"' => {
                has = true;
                while let Some(n) = it.next() {
                    match n {
                        '"' => break,
                        '\\' => cur.extend(it.next()),
                        n => cur.push(n),
                    }
                }
            }
            '\'' => {
                has = true;
                for n in it.by_ref() {
                    if n == '\'' {
                        break;
                    }
                    cur.push(n);
                }
            }
            '{' if !has => {
                let mut depth = 1;
                for n in it.by_ref() {
                    match n {
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        break;
                    }
                    cur.push(n);
                }
                out.push(cur.trim().to_owned());
                cur = String::new();
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

/// A command's flags and what follows them: the flags seen, the values
/// of those in `valued`, and the remaining words.
fn flags<'a>(words: &'a [String], valued: &str) -> (String, Vec<(char, &'a str)>, &'a [String]) {
    let mut seen = String::new();
    let mut values = Vec::new();
    let mut i = 0;
    while let Some(w) = words.get(i) {
        let Some(cluster) = w.strip_prefix('-').filter(|c| !c.is_empty()) else {
            break;
        };
        i += 1;
        if cluster == "-" {
            break;
        }
        for (at, f) in cluster.char_indices() {
            seen.push(f);
            if valued.contains(f) {
                // The value is the rest of the word, or the next word.
                let rest = &cluster[at + f.len_utf8()..];
                if !rest.is_empty() {
                    values.push((f, rest));
                } else if let Some(v) = words.get(i) {
                    values.push((f, v.as_str()));
                    i += 1;
                }
                break;
            }
        }
    }
    (seen, values, &words[i.min(words.len())..])
}

/// The key of a line of `list-keys`, and the command bound to it:
/// `bind-key [-r] [-N note] -T prefix KEY command ...`.
fn bound(line: &str) -> Option<(String, Vec<String>)> {
    let all = words(line);
    let rest = all.strip_prefix(&["bind-key".to_owned()])?;
    let (_, _, rest) = flags(rest, "NT");
    let (key, command) = rest.split_first()?;
    Some((key.clone(), command.to_vec()))
}

/// The key a line of `list-keys` binds.
fn bound_key(line: &str) -> Option<String> {
    bound(line).map(|(key, _)| key)
}

/// What the binding printed by `list-keys -T prefix KEY` does.
fn binding(line: &str) -> Binding {
    let Some((_, command)) = bound(line) else {
        return Binding::Plain;
    };
    let Some((name, args)) = command.split_first() else {
        return Binding::Plain;
    };
    let value = |values: &[(char, &str)], f: char| {
        values
            .iter()
            .find(|(v, _)| *v == f)
            .map(|(_, t)| (*t).to_owned())
    };
    match name.as_str() {
        "command-prompt" => {
            let (seen, values, template) = flags(args, "IptT");
            let label = value(&values, 'p');
            let initial = value(&values, 'I').unwrap_or_default();
            // tmux asks one question per comma-separated prompt.
            if label.as_deref().is_some_and(|l| l.contains(',')) || initial.contains(',') {
                return Binding::Unsupported("a prompt with several questions".into());
            }
            let label = label.map(|l| format!("{l} ")).unwrap_or_else(|| {
                match template.first().and_then(|t| t.split_whitespace().next()) {
                    Some(first) => format!("({first}) "),
                    None => ":".to_owned(),
                }
            });
            Binding::Asks(Prompt {
                kind: if seen.contains('1') || seen.contains('k') {
                    PromptKind::Key
                } else {
                    PromptKind::Text
                },
                label,
                initial,
            })
        }
        "confirm-before" | "confirm" => {
            let (_, values, command) = flags(args, "cpt");
            Binding::Asks(Prompt {
                kind: PromptKind::Confirm,
                label: value(&values, 'p')
                    .unwrap_or_else(|| format!("Confirm '{}'? (y/n)", command.join(" "))),
                initial: String::new(),
            })
        }
        "display-menu" | "menu" => Binding::Unsupported("a tmux menu".into()),
        "display-popup" | "popup" => Binding::Unsupported("a tmux popup".into()),
        // tmux 3.8's floating panes: a window that has one is not laid
        // out by Dreamer, so making one from a key would hide the window.
        "new-pane" => Binding::Unsupported("a floating pane".into()),
        "if-shell" | "if"
            if args.iter().any(|a| {
                let a = a.trim_start();
                a.starts_with("new-pane") || a.starts_with("break-pane -W")
            }) =>
        {
            Binding::Unsupported("a floating pane".into())
        }
        _ => Binding::Plain,
    }
}

/// What a bound command does, when it is one of the everyday ones a
/// person new to tmux looks for: `pane-left`, `pane-right`, `pane-up`,
/// `pane-down` (`select-pane -L` and so on), `zoom` (`resize-pane -Z`),
/// `new-window`, `split-right` (`split-window -h`), `split-down`
/// (`split-window`), `close-pane` (`kill-pane`, asked first or not),
/// `rename-window`, and `copy-mode`. A binding of several commands is
/// what its first one is.
fn everyday(command: &[String]) -> Option<&'static str> {
    let first = command.split(|w| w == ";").next()?;
    let (name, args) = first.split_first()?;
    // The command a question runs once answered.
    let asked = |valued: &str| -> Option<String> {
        let (_, _, rest) = flags(args, valued);
        Some(rest.first()?.split_whitespace().next()?.to_owned())
    };
    match name.as_str() {
        "select-pane" => {
            let (seen, _, _) = flags(args, "tT");
            let mut sides = [
                ('L', "pane-left"),
                ('R', "pane-right"),
                ('U', "pane-up"),
                ('D', "pane-down"),
            ]
            .into_iter()
            .filter(|(f, _)| seen.contains(*f));
            let side = sides.next()?;
            sides.next().is_none().then_some(side.1)
        }
        "resize-pane" => flags(args, "txy").0.contains('Z').then_some("zoom"),
        "new-window" => Some("new-window"),
        "split-window" => Some(if flags(args, "ceFlpt").0.contains('h') {
            "split-right"
        } else {
            "split-down"
        }),
        "kill-pane" => (!flags(args, "t").0.contains('a')).then_some("close-pane"),
        "confirm-before" => (asked("cpt")? == "kill-pane").then_some("close-pane"),
        "command-prompt" => (asked("IptT")? == "rename-window").then_some("rename-window"),
        "copy-mode" => flags(args, "st").0.is_empty().then_some("copy-mode"),
        _ => None,
    }
}

/// The window a bound command selects, when the binding is that one
/// command and nothing else: `select-window -t :=N` or `-t :N` with a
/// number, `next-window`, or `previous-window`. A binding with other
/// flags (`next-window -a`) or of several commands is not one: tmux runs
/// it as it is.
fn window_key(command: &[String]) -> Option<WindowKey> {
    match command {
        [name, flag, target] if name == "select-window" && flag == "-t" => {
            let n = target
                .strip_prefix(":=")
                .or_else(|| target.strip_prefix(':'))?;
            (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                .then(|| n.parse().ok())
                .flatten()
                .map(WindowKey::Index)
        }
        [name] if name == "next-window" => Some(WindowKey::Next),
        [name] if name == "previous-window" => Some(WindowKey::Previous),
        _ => None,
    }
}

/// How long a binding may take before it is taken to be waiting for
/// something only a person at an ordinary client could give it.
const BINDING_WAIT: Duration = Duration::from_secs(3);

/// Type the prefix and then `key` (a tmux key name) as a person at a
/// client looking at pane `target` would, so tmux looks both up in its
/// key tables and the user's own prefix bindings run there.
///
/// The typing is done by a short-lived control client of its own,
/// attached to the pane (which makes it the active pane, as focusing it
/// in Dreamer does) with `ignore-size,no-output`. A binding that acts on
/// its client (`detach-client`, a prompt) therefore touches only that
/// client, never the daemon's. The prefix is the server's `prefix`, or
/// `prefix2` when `prefix` is `None`; neither is changed.
///
/// A binding that asks first (`command-prompt`, `confirm-before`) is not
/// typed without an `answer`: its question comes back in
/// [`PrefixOutcome::prompt`], for the caller to ask. With an `answer`
/// (the text, a key name for a one-key prompt, `y` to confirm) the key is
/// typed, tmux opens its prompt on the short-lived client, and the
/// answer is typed into that prompt from a second such client, so tmux
/// itself fills the binding's template and runs it.
pub async fn prefix_key(
    config: &crate::ConnectionConfig,
    target: TmuxPaneId,
    key: &str,
    answer: Option<&str>,
) -> Result<PrefixOutcome, String> {
    typed_key(config, target, key, KeyTable::default(), answer).await
}

/// Type `key` on pane `target` as [`prefix_key`] does, looked up where
/// `at` says: after the prefix, in the session's default table (a key
/// bound without a prefix), or in a key table an earlier binding left the
/// person in. tmux keeps that table on the client that typed the key, and
/// the client here lives for one key; so the outcome names the table
/// ([`PrefixOutcome::table`], [`PrefixOutcome::repeat`]) and the caller
/// gives it back with the next key. The client is then put in the table
/// with `switch-client -T` and the key typed, so tmux looks it up and
/// runs it, and leaves the table for a key it does not bind, as it does
/// for a person.
///
/// A key with no binding in the default table is not typed
/// ([`PrefixOutcome::unbound`]): it belongs to the program, and the
/// caller sends it there.
pub async fn typed_key(
    config: &crate::ConnectionConfig,
    target: TmuxPaneId,
    key: &str,
    at: KeyTable<'_>,
    answer: Option<&str>,
) -> Result<PrefixOutcome, String> {
    let mut config = config.clone();
    config.session = pane(target);
    config.new_session_args = None;
    config.attach_flags = Some("ignore-size,no-output".into());
    // The second client, when there is one, reports nothing.
    let mut holder = config.clone();
    holder.report_unrequested = true;
    let (conn, events) = Connection::spawn(holder)
        .await
        .map_err(|e| format!("cannot attach a client to %{}: {e}", target.0))?;
    // Notifications must keep flowing for responses to arrive; what tmux
    // says to this client is kept.
    let said = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let listen = tokio::spawn(listen(events, said.clone()));
    let result = type_prefix_key(&conn, &config, key, at, answer).await;
    drop(conn);
    // The client's end is the last thing said: wait for it, briefly.
    let _ = tokio::time::timeout(Duration::from_millis(500), listen).await;
    let message = said
        .lock()
        .ok()
        .map(|s| s.join("\n"))
        .filter(|m| !m.is_empty());
    result.map(|mut out| {
        out.message = message;
        out
    })
}

/// Keep what tmux says to a client while a binding runs on it: the
/// binding's output and messages (`%message` lines), and a line of plain
/// text, which is how a control client is told that a command typed at
/// its prompt was refused (the connection ends on it).
async fn listen(
    mut events: tokio::sync::mpsc::Receiver<crate::ConnEvent>,
    said: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
) {
    use tmux_protocol::Notification;
    while let Some(e) = events.recv().await {
        let text = match e {
            crate::ConnEvent::Notification(Notification::Unknown { name, rest })
                if name == "message" =>
            {
                Some(String::from_utf8_lossy(&rest).trim().to_owned())
            }
            crate::ConnEvent::Unrequested(r) => Some(
                r.body
                    .iter()
                    .map(|l| {
                        let l = String::from_utf8_lossy(l);
                        l.strip_prefix("%message ").unwrap_or(&l).to_owned()
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            crate::ConnEvent::Closed { error: Some(e) } => e
                .strip_prefix("unexpected line outside a response: `")
                .and_then(|t| t.strip_suffix('`'))
                .map(str::to_owned),
            _ => None,
        };
        if let Some(t) = text.filter(|t| !t.is_empty())
            && let Ok(mut s) = said.lock()
        {
            s.push(t);
        }
    }
}

/// The line `list-keys` prints for `key` in `table`, or for the table's
/// `Any` key, which tmux runs for a key with no binding of its own.
async fn bound_line(conn: &Connection, table: &str, key: &str) -> Option<String> {
    for key in [key, "Any"] {
        let line = conn
            .execute(
                TmuxCommand::new("list-keys")
                    .opt("-T", table.to_owned())
                    .arg(key.to_owned()),
            )
            .await
            .ok()
            .and_then(|r| r.first().map(first_line))
            .filter(|l| !l.is_empty());
        if line.is_some() {
            return line;
        }
    }
    None
}

/// Whether a line of `list-keys` is a repeating binding (`bind-key -r`).
fn repeats(line: &str) -> bool {
    let all = words(line);
    all.strip_prefix(&["bind-key".to_owned()])
        .is_some_and(|rest| flags(rest, "NT").0.contains('r'))
}

async fn type_prefix_key(
    conn: &Connection,
    config: &crate::ConnectionConfig,
    key: &str,
    at: KeyTable<'_>,
    answer: Option<&str>,
) -> Result<PrefixOutcome, String> {
    let show = |format: &'static str| {
        TmuxCommand::new("display-message")
            .flag("-p")
            .format(format)
    };
    let r = conn
        .execute(
            Batch::new()
                .push(show_global("prefix", false))
                .push(show_global("prefix2", false))
                // A client starts in its session's default key table.
                .push(show("#{client_key_table}"))
                .push(show("#{session_id}"))
                .push(show("#{repeat-time} #{initial-repeat-time}")),
        )
        .await
        .map_err(|e| failure_message(&e))?;
    let line = |i: usize| r.get(i).map(first_line).unwrap_or_default();
    let prefixes: Vec<String> = [line(0), line(1)]
        .into_iter()
        .filter(|p| !p.is_empty() && p != "None")
        .collect();
    let default = Some(line(2))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "root".to_owned());
    let session = line(3);
    let times = line(4);
    let mut times = times.split(' ').map(|t| t.parse::<u64>().unwrap_or(0));
    let (repeat_time, initial_repeat) = (times.next().unwrap_or(0), times.next().unwrap_or(0));
    // The table the key is looked up in first, and whether that is the
    // default one.
    let mut table = match at.table {
        None => "prefix".to_owned(),
        Some("root") => default.clone(),
        Some(t) => t.to_owned(),
    };
    if at.table.is_none() && prefixes.is_empty() {
        return Err("tmux has no prefix key (prefix and prefix2 are None)".into());
    }
    // The prefix comes before any table but its own.
    if at.table.is_some() && table != "prefix" && prefixes.iter().any(|p| p == key) {
        return Ok(PrefixOutcome {
            table: Some("prefix".into()),
            ..PrefixOutcome::default()
        });
    }
    // What the key is bound to: in the table, or else in the default
    // table, where tmux looks next.
    let mut found = None;
    if table != default {
        found = bound_line(conn, &table, key).await;
        if at.repeating && !found.as_deref().is_some_and(repeats) {
            // A key that does not repeat ends the repeating, and is
            // looked up as any other key.
            if prefixes.iter().any(|p| p == key) {
                return Ok(PrefixOutcome {
                    table: Some("prefix".into()),
                    ..PrefixOutcome::default()
                });
            }
            table = default.clone();
            found = None;
        }
    }
    if table == default {
        found = bound_line(conn, &table, key).await;
        if found.is_none() {
            return Ok(PrefixOutcome {
                unbound: true,
                ..PrefixOutcome::default()
            });
        }
    } else if found.is_none() {
        found = bound_line(conn, &default, key).await;
        if found.is_none() && at.table.is_some() {
            // Bound nowhere: tmux drops the key and leaves the table.
            return Ok(PrefixOutcome::default());
        }
    }
    // A repeating binding holds its table for `repeat-time`; the first
    // time for `initial-repeat-time`, when that is set.
    let held_for = if !at.repeating && initial_repeat > 0 {
        initial_repeat
    } else {
        repeat_time
    };
    let repeat = found
        .as_deref()
        .is_some_and(repeats)
        .then_some(held_for)
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis);
    let bound = found.as_deref().map_or(Binding::Plain, binding);
    let asked = match bound {
        Binding::Unsupported(name) => {
            return Ok(PrefixOutcome {
                unsupported: Some(name),
                ..PrefixOutcome::default()
            });
        }
        Binding::Asks(mut prompt) => {
            let Some(answer) = answer else {
                for text in [&mut prompt.label, &mut prompt.initial] {
                    if text.contains('#') {
                        let r = conn
                            .execute(
                                TmuxCommand::new("display-message")
                                    .flag("-p")
                                    .format(text.clone()),
                            )
                            .await
                            .map_err(|e| failure_message(&e))?;
                        *text = r.first().map(first_line).unwrap_or_default();
                    }
                }
                return Ok(PrefixOutcome {
                    prompt: Some(prompt),
                    ..PrefixOutcome::default()
                });
            };
            Some((prompt.kind, answer))
        }
        Binding::Plain => None,
    };
    let me = match asked {
        Some(_) => {
            let r = conn
                .execute(show("#{client_name}"))
                .await
                .map_err(|e| failure_message(&e))?;
            r.first().map(first_line).unwrap_or_default()
        }
        None => String::new(),
    };
    let send = TmuxCommand::new("send-keys").flag("-K");
    let typed = match at.table {
        None => Batch::new().push(send.arg(prefixes[0].clone()).arg(key.to_owned())),
        Some(_) if table == default => Batch::new().push(send.arg(key.to_owned())),
        Some(_) => Batch::new()
            .push(TmuxCommand::new("switch-client").opt("-T", table.clone()))
            .push(send.arg(key.to_owned())),
    };
    conn.execute(typed).await.map_err(|e| failure_message(&e))?;
    if let Some((kind, answer)) = asked {
        // tmux's prompt is open on this client, and this client's
        // commands wait behind it: the answer is typed by another.
        let (other, mut events) = Connection::spawn(config.clone())
            .await
            .map_err(|e| format!("cannot attach a second client: {e}"))?;
        let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });
        let to = |c: TmuxCommand| c.flag("-K").opt("-c", me.clone());
        let keys = match kind {
            PromptKind::Text => {
                // The prompt starts with the binding's own text; what was
                // asked for replaces it.
                let b = Batch::new().push(to(TmuxCommand::new("send-keys")).arg("C-u"));
                let b = if answer.is_empty() {
                    b
                } else {
                    b.push(
                        to(TmuxCommand::new("send-keys"))
                            .flag("-l")
                            .arg(answer.to_owned()),
                    )
                };
                b.push(to(TmuxCommand::new("send-keys")).arg("Enter"))
            }
            PromptKind::Key | PromptKind::Confirm => {
                Batch::new().push(to(TmuxCommand::new("send-keys")).arg(answer.to_owned()))
            }
        };
        let typed = other.execute(keys).await;
        drop(other);
        drain.abort();
        typed.map_err(|e| failure_message(&e))?;
    }
    // The binding was queued on this client after send-keys answered, so
    // this runs once it is done. A binding that detached the client ends
    // the connection instead.
    let state = match tokio::time::timeout(
        BINDING_WAIT,
        conn.execute(
            Batch::new()
                .push(show("#{pane_id} #{pane_in_mode} #{pane_mode}"))
                .push(show("#{client_key_table}"))
                .push(show("#{key-table}"))
                .push(show("#{session_id}")),
        ),
    )
    .await
    {
        Ok(Ok(r)) => r,
        Ok(Err(CommandError::Closed)) => return Ok(PrefixOutcome::default()),
        Ok(Err(e)) => return Err(failure_message(&e)),
        Err(_) => {
            return Err(
                "the key's binding is waiting for something only a tmux client shows (a prompt or a menu)"
                    .into(),
            );
        }
    };
    let line = |i: usize| state.get(i).map(first_line).unwrap_or_default();
    let (pane_state, now, now_default) = (line(0), line(1), line(2));
    let mut parts = pane_state.split(' ');
    let (pane_id, in_mode, mode) = (parts.next(), parts.next(), parts.next());
    let mut out = PrefixOutcome {
        table: Some(now).filter(|t| !t.is_empty() && *t != now_default),
        active: pane_id
            .filter(|_| line(3) == session)
            .and_then(|p| p.strip_prefix('%')?.parse().ok())
            .map(TmuxPaneId),
        ..PrefixOutcome::default()
    };
    // tmux keeps the table of a repeating binding for its time only.
    out.repeat = repeat.filter(|_| out.table.is_some());
    let (Some(pane_id), Some("1")) = (pane_id, in_mode) else {
        return Ok(out);
    };
    conn.execute(
        TmuxCommand::new("copy-mode")
            .flag("-q")
            .opt("-t", pane_id.to_owned()),
    )
    .await
    .map_err(|e| failure_message(&e))?;
    out.mode_cancelled = Some(
        mode.filter(|m| !m.is_empty())
            .unwrap_or("a mode")
            .to_owned(),
    );
    Ok(out)
}

#[cfg(test)]
mod prefix_tests {
    use super::{
        Binding, Prompt, PromptKind, WindowKey, binding, bound, everyday, window_key, words,
    };

    #[test]
    fn a_binding_line_is_split_as_tmux_writes_it() {
        assert_eq!(
            words(r##"bind-key -T prefix \$ command-prompt -I "#S" { rename-session "%%" }"##),
            [
                "bind-key",
                "-T",
                "prefix",
                "$",
                "command-prompt",
                "-I",
                "#S",
                r##"rename-session "%%""##
            ]
        );
        assert_eq!(
            words(r##"a "b \"c\" d" 'e "f' g\ h"##),
            ["a", r##"b "c" d"##, r##"e "f"##, "g h"]
        );
    }

    #[test]
    fn tmux_default_prompt_bindings_are_recognized() {
        let asks = |kind, label: &str, initial: &str| {
            Binding::Asks(Prompt {
                kind,
                label: label.into(),
                initial: initial.into(),
            })
        };
        for (line, want) in [
            (
                r##"bind-key    -T prefix ,       command-prompt -I "#W" { rename-window "%%" }"##,
                asks(PromptKind::Text, "(rename-window) ", "#W"),
            ),
            (
                "bind-key    -T prefix :       command-prompt",
                asks(PromptKind::Text, ":", ""),
            ),
            (
                r##"bind-key    -T prefix \'      command-prompt -p index { select-window -t ":%%" }"##,
                asks(PromptKind::Text, "index ", ""),
            ),
            (
                r##"bind-key    -T prefix /       command-prompt -k -p key { list-keys -1N "%%" }"##,
                asks(PromptKind::Key, "key ", ""),
            ),
            (
                r##"bind-key    -T prefix x       confirm-before -p "kill-pane #P? (y/n)" kill-pane"##,
                asks(PromptKind::Confirm, "kill-pane #P? (y/n)", ""),
            ),
            (
                "bind-key    -T prefix X       confirm-before kill-server",
                asks(PromptKind::Confirm, "Confirm 'kill-server'? (y/n)", ""),
            ),
            (
                r##"bind-key    -T prefix <       display-menu -T "#[align=centre]x" -x W -y W Swap l { swap-window }"##,
                Binding::Unsupported("a tmux menu".into()),
            ),
            (
                "bind-key    -T prefix *       new-pane",
                Binding::Unsupported("a floating pane".into()),
            ),
            (
                r##"bind-key    -T prefix Tab     new-pane -E -X 0 -Y 0 -x "75%" -y "30%" \; move-pane -P bottom-centre"##,
                Binding::Unsupported("a floating pane".into()),
            ),
            (
                r##"bind-key    -T prefix @       if-shell -F "#{pane_floating_flag}" { join-pane } { break-pane -W }"##,
                Binding::Unsupported("a floating pane".into()),
            ),
            (
                r##"bind-key    -T prefix M-Up    if-shell -F "#{?floating_pane_flag}" { resize-pane -D -5 } { resize-pane -U 5 }"##,
                Binding::Plain,
            ),
            (
                r##"bind-key    -T prefix M       command-prompt -p "a,b" { x "%1" "%2" }"##,
                Binding::Unsupported("a prompt with several questions".into()),
            ),
            ("bind-key    -T prefix c       new-window", Binding::Plain),
            (
                "bind-key -r -T prefix M-Up    resize-pane -U 5",
                Binding::Plain,
            ),
            ("", Binding::Plain),
        ] {
            assert_eq!(binding(line), want, "{line}");
        }
    }

    #[test]
    fn everyday_bindings_are_named_by_what_they_do() {
        for (line, want) in [
            (
                "bind-key -r -T prefix Left    select-pane -L",
                Some("pane-left"),
            ),
            (
                "bind-key    -T prefix l       select-pane -R",
                Some("pane-right"),
            ),
            (
                "bind-key -r -T prefix Up      select-pane -U",
                Some("pane-up"),
            ),
            (
                "bind-key -r -T prefix Down    select-pane -D",
                Some("pane-down"),
            ),
            // Marking a pane, or selecting one by name, moves nowhere.
            ("bind-key    -T prefix m       select-pane -m", None),
            (r"bind-key    -T prefix \;      last-pane", None),
            ("bind-key    -T prefix z       resize-pane -Z", Some("zoom")),
            ("bind-key -r -T prefix M-Up    resize-pane -U 5", None),
            (
                "bind-key    -T prefix c       new-window",
                Some("new-window"),
            ),
            (
                r##"bind-key    -T prefix C       new-window -c "#{pane_current_path}""##,
                Some("new-window"),
            ),
            (
                "bind-key    -T prefix %       split-window -h",
                Some("split-right"),
            ),
            (
                r##"bind-key    -T prefix |       split-window -c "#{pane_current_path}" -h"##,
                Some("split-right"),
            ),
            (
                r##"bind-key    -T prefix \"      split-window"##,
                Some("split-down"),
            ),
            // `-l h` is a size, not the flag.
            (
                "bind-key    -T prefix -       split-window -l h",
                Some("split-down"),
            ),
            (
                r##"bind-key    -T prefix x       confirm-before -p "kill-pane #P? (y/n)" kill-pane"##,
                Some("close-pane"),
            ),
            (
                "bind-key    -T prefix X       kill-pane",
                Some("close-pane"),
            ),
            ("bind-key    -T prefix O       kill-pane -a", None),
            (
                r##"bind-key    -T prefix &       confirm-before -p "kill-window #W? (y/n)" kill-window"##,
                None,
            ),
            (
                r##"bind-key    -T prefix ,       command-prompt -I "#W" { rename-window "%%" }"##,
                Some("rename-window"),
            ),
            (
                r##"bind-key    -T prefix $       command-prompt -I "#S" { rename-session "%%" }"##,
                None,
            ),
            ("bind-key    -T prefix [       copy-mode", Some("copy-mode")),
            ("bind-key    -T prefix PPage   copy-mode -u", None),
            // Several commands: what the first one does.
            (
                r##"bind-key    -T prefix v       split-window -h \; select-layout even-horizontal"##,
                Some("split-right"),
            ),
            ("bind-key    -T prefix d       detach-client", None),
        ] {
            let (_, command) = bound(line).expect("a binding");
            assert_eq!(everyday(&command), want, "{line}");
        }
    }

    #[test]
    fn a_key_that_only_selects_a_window_is_named_by_the_window() {
        for (line, want) in [
            (
                "bind-key    -T prefix 0       select-window -t :=0",
                Some(WindowKey::Index(0)),
            ),
            (
                "bind-key    -T prefix 9       select-window -t :=9",
                Some(WindowKey::Index(9)),
            ),
            (
                "bind-key    -T prefix F1      select-window -t :12",
                Some(WindowKey::Index(12)),
            ),
            (
                "bind-key    -T prefix n       next-window",
                Some(WindowKey::Next),
            ),
            (
                "bind-key    -T prefix p       previous-window",
                Some(WindowKey::Previous),
            ),
            // The next window with an alert, the last one, a window by
            // name or of another session, and a binding that does more:
            // tmux runs those as they are.
            ("bind-key    -T prefix M-n     next-window -a", None),
            ("bind-key    -T prefix l       last-window", None),
            (
                "bind-key    -T prefix 1       select-window -t :=logs",
                None,
            ),
            ("bind-key    -T prefix 1       select-window -t :+", None),
            (
                "bind-key    -T prefix 1       select-window -t work:1",
                None,
            ),
            (
                r"bind-key    -T prefix 1       select-window -t :=1 \; resize-pane -Z",
                None,
            ),
            ("bind-key    -T prefix 1       select-pane -t :.1", None),
        ] {
            let (_, command) = bound(line).expect("a binding");
            assert_eq!(window_key(&command), want, "{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{view_mode_excerpt, web_surface, web_url_allowed};

    #[test]
    fn a_view_mode_s_excerpt_is_its_last_lines_each_of_bounded_length() {
        let lines: Vec<String> = (1..=20).map(|i| format!("line {i}")).collect();
        let kept = view_mode_excerpt(&lines);
        assert_eq!(kept.len(), 8);
        assert_eq!((kept[0].as_str(), kept[7].as_str()), ("line 13", "line 20"));
        assert_eq!(view_mode_excerpt(&lines[..2]), &lines[..2]);
        assert!(view_mode_excerpt(&[]).is_empty());
        // Cut by characters, never inside one.
        let long = view_mode_excerpt(&["é".repeat(300), "é".repeat(200)]);
        assert_eq!(long[0], format!("{}…", "é".repeat(200)));
        assert_eq!(long[1], "é".repeat(200));
    }

    #[test]
    fn a_web_pane_shows_only_page_urls() {
        for url in [
            "https://example.com/",
            "HTTP://localhost:3000",
            "file:///tmp/index.html",
            "data:text/html,<p>hi</p>",
            "about:blank",
        ] {
            assert!(web_url_allowed(url), "{url}");
        }
        for url in [
            "javascript:alert(1)",
            "about:config",
            "chrome://settings",
            "ftp://example.com",
            "https://example.com/\n",
            "",
        ] {
            assert!(!web_url_allowed(url), "{url}");
        }
        assert_eq!(web_surface("web:https://a.test"), Some("https://a.test"));
        assert_eq!(web_surface("web:javascript:x"), None);
        assert_eq!(web_surface("app:x"), None);
    }
}
