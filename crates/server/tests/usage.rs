//! `system.usage`: the host's CPU, memory, load, and uptime. The values
//! are plausible (memory matches the system's own figure, a busy loop
//! shows as CPU), one sampler delivers a sample a step while somebody
//! listens and stops after the last one leaves, and a grant without the
//! method is refused.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use api::{Request, Response};
use client::Client;
use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

const EXE: &str = env!("CARGO_BIN_EXE_dreamerd");

struct Setup {
    root: PathBuf,
    _tmux: TmuxServer,
    daemon: Child,
}

impl Setup {
    fn new() -> Setup {
        let root = PathBuf::from(format!("/tmp/drm-usage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        let tmux = TmuxServer::start(80, 24, "/bin/sh").expect("tmux");
        let daemon = Command::new(EXE)
            .args(["--background", "--tmux-socket", tmux.socket(), "--tmux"])
            .arg(tmux_program())
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            .env("DREAMER_CONFIG_DIR", root.join("config"))
            .env("DREAMER_DATA_DIR", root.join("data"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("dreamerd");
        Setup {
            root,
            _tmux: tmux,
            daemon,
        }
    }

    async fn client(&self) -> Client {
        let socket = self.root.join("rt/dreamerd.sock");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match Client::connect(&socket, "test").await {
                Ok(c) => return c,
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(50)).await
                }
                Err(e) => panic!("daemon never answered: {e}"),
            }
        }
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        if let Some(pid) = std::fs::read_to_string(self.root.join("rt/dreamerd.lock"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|p| platform::process_alive(*p))
        {
            let _ = Command::new("kill").arg(pid.to_string()).status();
        }
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn usage(c: &Client, history: Option<u32>, once: bool) -> api::SystemUsage {
    match c
        .call(Request::SystemUsage(api::SystemUsageRequest {
            history,
            once,
        }))
        .await
    {
        Ok(Response::SystemUsage(u)) => u,
        other => panic!("system.usage: {other:?}"),
    }
}

/// Physical memory as the system itself reports it.
fn os_memory() -> u64 {
    if cfg!(target_os = "macos") {
        let out = Command::new("sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .expect("sysctl");
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .expect("hw.memsize")
    } else {
        let text = std::fs::read_to_string("/proc/meminfo").expect("meminfo");
        let kb: u64 = text
            .lines()
            .find_map(|l| l.strip_prefix("MemTotal:"))
            .and_then(|v| v.split_whitespace().next()?.parse().ok())
            .expect("MemTotal");
        kb * 1024
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn usage_is_plausible_sampled_at_the_step_and_stops_with_its_last_listener() {
    let s = Setup::new();
    let c = s.client().await;

    // One reading, with nobody listening: plausible, and no sampler.
    let one = usage(&c, None, true).await;
    let now = one.latest.clone().expect("a sample");
    assert_eq!(now.memory_total, os_memory());
    assert!(now.memory_used > 0 && now.memory_used <= now.memory_total);
    assert!(!now.cores.is_empty() && now.cores.iter().all(|c| (0.0..=1.0).contains(c)));
    assert!((0.0..=1.0).contains(&now.cpu));
    assert!(now.load1 >= 0.0 && now.uptime_s > 0);
    assert!(!one.sampling, "a `once` call does not start the sampler");

    // A busy loop raises the CPU: one core's worth, at least half of it
    // seen, among however many cores there are.
    let cores = now.cores.len() as f64;
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = stop.clone();
    let spin = std::thread::spawn(move || {
        let mut x = 0u64;
        while !flag.load(std::sync::atomic::Ordering::Relaxed) {
            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
        }
    });

    // Listening: the sampler runs, a sample a step.
    let step = Duration::from_millis(u64::from(one.step_ms));
    assert_eq!(one.step_ms, 1000);
    let first = usage(&c, Some(60), false).await;
    assert!(first.sampling);
    let begun = Instant::now();
    let mut busiest = 0.0f64;
    let mut seen = first.samples.len();
    while begun.elapsed() < step * 4 + Duration::from_millis(500) {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let u = usage(&c, Some(60), false).await;
        seen = u.samples.len();
        busiest = u.samples.iter().map(|s| s.cpu).fold(busiest, f64::max);
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = spin.join();
    // About four and a half steps passed: the first sample and one a step.
    assert!((4..=6).contains(&seen), "{seen} samples in 4.5 steps");
    let u = usage(&c, Some(60), true).await;
    let times: Vec<u64> = u.samples.iter().map(|s| s.time_unix_ms).collect();
    for pair in times.windows(2).skip(1) {
        let gap = pair[1] - pair[0];
        assert!(
            (800..=1400).contains(&gap),
            "samples {gap} ms apart: {times:?}"
        );
    }
    assert!(
        busiest >= 0.5 / cores,
        "a busy loop showed as at most {busiest} of {cores} cores"
    );

    // Nobody listens any more: the sampler stops, and keeps nothing new.
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if !usage(&c, None, true).await.sampling {
            break;
        }
        assert!(Instant::now() < deadline, "the sampler never stopped");
    }
    let kept = usage(&c, Some(600), true).await.samples.len();
    tokio::time::sleep(step * 2 + Duration::from_millis(300)).await;
    let later = usage(&c, Some(600), true).await;
    assert_eq!(later.samples.len(), kept, "sampled with nobody listening");
    assert!(!later.sampling);

    // A grant without the method is refused; with it, allowed.
    let narrow = s.client().await;
    narrow
        .call(Request::GrantsNarrow(api::Grant {
            methods: vec!["tmux.topology".into()],
            ..api::Grant::default()
        }))
        .await
        .expect("narrow");
    let refused = narrow
        .call(Request::SystemUsage(api::SystemUsageRequest::default()))
        .await;
    assert!(
        matches!(&refused, Err(client::ClientError::Rpc(e)) if e.code == api::code::FORBIDDEN),
        "{refused:?}"
    );
    let allowed = s.client().await;
    allowed
        .call(Request::GrantsNarrow(api::Grant {
            methods: vec!["system.usage".into()],
            ..api::Grant::default()
        }))
        .await
        .expect("narrow");
    assert!(
        allowed
            .call(Request::SystemUsage(api::SystemUsageRequest {
                once: true,
                ..api::SystemUsageRequest::default()
            }))
            .await
            .is_ok()
    );
}
