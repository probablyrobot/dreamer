//! `dream usage`: the CPU, memory, load, and uptime of the daemon's host
//! (`system.usage`), or of a connected remote host.

use api::{Request, Response};

use crate::daemon::DaemonArgs;

const USAGE: &str = "usage: dream usage [--host NAME] [--json]";

fn bytes(n: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    format!("{:.1} GiB", n as f64 / GIB)
}

fn uptime(s: u64) -> String {
    let (d, h, m) = (s / 86_400, s % 86_400 / 3600, s % 3600 / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m")
    }
}

/// `dream usage [--host NAME] [--json]`: one reading, without keeping the
/// sampler going.
pub fn run(d: &DaemonArgs, args: &[String]) -> Result<(), String> {
    let (mut host, mut json) = (None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--host" => host = Some(it.next().ok_or(USAGE)?.clone()),
            _ => return Err(USAGE.into()),
        }
    }
    let request = Request::SystemUsage(api::SystemUsageRequest {
        once: true,
        ..api::SystemUsageRequest::default()
    });
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let answer = rt.block_on(async {
        let c = crate::remote::session(d).await?;
        match &host {
            None => c.call(request).await.map_err(crate::daemon::explain),
            Some(name) => {
                let Response::HostsCall(r) = c
                    .call(Request::HostsCall(api::HostCall {
                        name: name.clone(),
                        method: "system.usage".into(),
                        payload: request.encode(),
                    }))
                    .await
                    .map_err(crate::daemon::explain)?
                else {
                    return Err("unexpected reply".to_owned());
                };
                Response::decode("system.usage", &r.payload).map_err(|e| e.to_string())
            }
        }
    })?;
    let Response::SystemUsage(u) = answer else {
        return Err("unexpected reply".into());
    };
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&u).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let s = u.latest.ok_or("no sample")?;
    let percent = |v: f64| format!("{:.0}%", v * 100.0);
    println!("cpu     {} of {} cores", percent(s.cpu), s.cores.len());
    println!(
        "memory  {} of {} ({})",
        bytes(s.memory_used),
        bytes(s.memory_total),
        percent(s.memory_used as f64 / s.memory_total.max(1) as f64)
    );
    println!("load    {:.2} {:.2} {:.2}", s.load1, s.load5, s.load15);
    println!("uptime  {}", uptime(s.uptime_s));
    Ok(())
}
