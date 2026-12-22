//! A Kosmonaut server of a test's own: the `kosmonaut-server` program
//! `DREAMER_KOSMONAUT_SERVER` names (built from the pinned source with its
//! `grpc` feature), on a free loopback port, with a new database in a
//! temporary directory. Authentication is off unless asked for; then the
//! server has no users, so it refuses every token. Stopped and removed on
//! drop. Without the variable, tests that need a server say so and pass.
//!
//! The server is ready when it says so: its log line `kosmonaut-server
//! listening` names the address it bound. A connection the port accepts is
//! no sign of it. The server takes a port number, not port 0, so the port
//! is one found free a moment earlier, and until the server binds it
//! something else can listen there: another listener the system gave the
//! same port, or the very socket that found it, which a child being
//! spawned on another thread holds open until it execs. A server that
//! could not bind says that instead and exits, and is started on another
//! port.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

pub struct TestServer {
    pub url: String,
    port: u16,
    auth: bool,
    dir: PathBuf,
    program: PathBuf,
    child: Option<Child>,
}

/// A port nothing listened on a moment ago, and that no other test of this
/// process was given: a test that stops its server starts it again on the
/// same port, which must not have gone to another test's server meanwhile.
fn free_port() -> u16 {
    static GIVEN: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(Vec::new());
    let mut given = GIVEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    loop {
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .and_then(|l| l.local_addr())
            .expect("a free port")
            .port();
        if !given.contains(&port) {
            given.push(port);
            return port;
        }
    }
}

/// The address in the server's `kosmonaut-server listening` log line (JSON,
/// one event a line), or `None` for any other line.
fn listening(line: &str) -> Option<std::net::SocketAddr> {
    if !line.contains(r#""message":"kosmonaut-server listening""#) {
        return None;
    }
    let (_, rest) = line.split_once(r#""addr":""#)?;
    rest.split_once('"')?.0.parse().ok()
}

/// Why a started server is not serving.
enum Failed {
    /// Its port was taken before it could bind it.
    PortTaken(String),
    Other(String),
}

impl TestServer {
    pub fn start(name: &str, auth: bool) -> Option<TestServer> {
        let Some(program) = std::env::var_os("DREAMER_KOSMONAUT_SERVER") else {
            eprintln!("{name}: skipped, DREAMER_KOSMONAUT_SERVER is not set");
            return None;
        };
        let program = PathBuf::from(program);
        assert!(
            program.is_file(),
            "DREAMER_KOSMONAUT_SERVER={} is not a program",
            program.display()
        );
        let dir = std::env::temp_dir().join(format!("drm-kserver-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("server dir");
        let mut s = TestServer {
            url: String::new(),
            port: 0,
            auth,
            dir,
            program,
            child: None,
        };
        // Another port for a start that lost its port. A few are enough:
        // losing one takes another listener on that very port.
        let mut lost = 0;
        loop {
            s.port = free_port();
            s.url = format!("grpc://127.0.0.1:{}", s.port);
            match s.run() {
                Ok(()) => return Some(s),
                Err(Failed::PortTaken(_)) if lost < 4 => lost += 1,
                Err(Failed::PortTaken(log) | Failed::Other(log)) => panic!("{log}"),
            }
        }
    }

    /// Start it again on the same port and database.
    pub fn restart(&mut self) {
        if let Err(Failed::PortTaken(log) | Failed::Other(log)) = self.run() {
            panic!("{log}");
        }
    }

    /// Start the server on `self.port` and wait until it says it listens
    /// there.
    fn run(&mut self) -> Result<(), Failed> {
        assert!(self.child.is_none(), "already running");
        let auth = if self.auth {
            format!(
                "auth:\n  mode: required\n  hmac_secret_file: {}\n",
                self.dir.join("secret").display()
            )
        } else {
            "auth:\n  mode: disabled\n".to_owned()
        };
        // `info` and `json`: the level and the shape of the line that says
        // where the server listens.
        std::fs::write(
            self.dir.join("server.yaml"),
            format!(
                "listeners:\n  - addr: 127.0.0.1:{}\ndatabase:\n  path: {}\n{auth}\
                 logging:\n  level: info\n  format: json\n",
                self.port,
                self.dir.join("data").display()
            ),
        )
        .expect("server config");
        // This start's output only: what the server's failure is read from.
        let log_path = self.dir.join("server.log");
        let mut log = std::fs::File::create(&log_path).expect("server log");
        let mut child = Command::new(&self.program)
            .arg("--config")
            .arg(self.dir.join("server.yaml"))
            // Its gRPC access log goes to `./logs` unless this says where.
            .env("KOSMONAUT_LOGS_DIR", self.dir.join("logs"))
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("kosmonaut-server");
        // The server logs to its standard output and says why it gave up on
        // its standard error. Both are read as they are written and kept in
        // `server.log`; the channel closes when both have ended, which is
        // when the server has exited.
        let (said, hears) = mpsc::channel();
        let out = BufReader::new(child.stdout.take().expect("server output"));
        let err = BufReader::new(child.stderr.take().expect("server errors"));
        let mut err_log = log.try_clone().expect("log");
        let err_done = said.clone();
        std::thread::spawn(move || {
            for line in err.lines().map_while(Result::ok) {
                let _ = writeln!(err_log, "{line}");
            }
            drop(err_done);
        });
        std::thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                let _ = writeln!(log, "{line}");
                if let Some(addr) = listening(&line) {
                    let _ = said.send(addr);
                }
            }
        });
        match hears.recv_timeout(Duration::from_secs(30)) {
            Ok(addr) => {
                assert_eq!(
                    addr,
                    std::net::SocketAddr::from(([127, 0, 0, 1], self.port)),
                    "kosmonaut-server listens elsewhere"
                );
                self.child = Some(child);
                Ok(())
            }
            Err(e) => {
                let _ = child.kill();
                let status = child.wait();
                let log = std::fs::read_to_string(&log_path).unwrap_or_default();
                Err(match e {
                    mpsc::RecvTimeoutError::Timeout => {
                        Failed::Other(format!("kosmonaut-server never listened:\n{log}"))
                    }
                    mpsc::RecvTimeoutError::Disconnected => {
                        let said = format!("kosmonaut-server exited ({status:?}):\n{log}");
                        let bind = format!(
                            "failed to bind 127.0.0.1:{}: Address already in use",
                            self.port
                        );
                        if log.contains(&bind) {
                            Failed::PortTaken(said)
                        } else {
                            Failed::Other(said)
                        }
                    }
                })
            }
        }
    }

    pub fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
