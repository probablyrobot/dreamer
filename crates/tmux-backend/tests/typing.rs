//! Typing a command line into a test server's shell: the line goes in
//! only once the shell waits for one, so its output has lines of its own.
//! The server is isolated; nothing touches the user's tmux.

use tmux_backend::TmuxServer;

#[test]
fn a_line_is_typed_only_once_the_shell_is_at_its_prompt() {
    // The shell comes up late, and its first command takes a while: both
    // lines would otherwise be typed ahead of the shell.
    let server = TmuxServer::start(80, 24, "sh -c 'sleep 1; exec /bin/sh'").expect("tmux");
    // Markers are split with quotes so the typed command is not one.
    server
        .type_line("main", "sleep 1; echo FIR''ST")
        .expect("first");
    server.type_line("main", "echo SEC''OND").expect("second");
    server.wait_prompt("main").expect("prompt");
    let screen = server
        .run_checked(&["capture-pane", "-p", "-t", "main"])
        .expect("capture");
    let markers: Vec<&str> = screen
        .lines()
        .map(str::trim_end)
        .filter(|l| matches!(*l, "FIRST" | "SECOND"))
        .collect();
    assert_eq!(
        markers,
        ["FIRST", "SECOND"],
        "each on its own line:\n{screen}"
    );
}

#[test]
fn a_program_that_shows_no_prompt_is_reported_with_its_screen() {
    let server = TmuxServer::start(80, 24, "sh -c 'echo no shell here; exec cat'").expect("tmux");
    let e = server
        .wait_prompt_for("main", std::time::Duration::from_millis(300))
        .expect_err("cat shows no prompt");
    assert_eq!(e.kind(), std::io::ErrorKind::TimedOut);
    assert!(e.to_string().contains("no shell here"), "{e}");
}
