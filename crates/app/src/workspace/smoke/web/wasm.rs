//! More of the web smoke's WebAssembly stage, on the example's isolated
//! page (`examples/apps/particles`): that its workers move the particles
//! in shared memory and its Rust code reaches the bridge, and what a
//! page may use here, measured by the example's `limits.html`.

use std::time::{Duration, Instant};

use gpui::{AnyWindowHandle, AsyncApp, WeakEntity};

use super::super::super::Workspace;
use super::{eval, fail};

/// The size of the module `limits.html` compiles.
pub(super) const BIG_MODULE_BYTES: usize = 8 * 1024 * 1024;

/// A valid WebAssembly module of about `bytes` bytes: functions of one
/// type, each a long run of additions.
pub(super) fn big_module(bytes: usize) -> Vec<u8> {
    fn leb(mut n: usize, out: &mut Vec<u8>) {
        loop {
            let byte = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                out.push(byte);
                return;
            }
            out.push(byte | 0x80);
        }
    }
    fn section(id: u8, body: &[u8], out: &mut Vec<u8>) {
        out.push(id);
        leb(body.len(), out);
        out.extend(body);
    }
    // One function: no locals; `x = x + 1` a thousand times; `x`.
    let mut function = vec![0x00];
    for _ in 0..1000 {
        function.extend([0x20, 0x00, 0x41, 0x01, 0x6a, 0x21, 0x00]);
    }
    function.extend([0x20, 0x00, 0x0b]);
    let count = (bytes / function.len()).max(1);
    let mut module = b"\0asm\x01\0\0\0".to_vec();
    // Types: one, (i32) -> i32.
    section(1, &[0x01, 0x60, 0x01, 0x7f, 0x01, 0x7f], &mut module);
    let mut functions = Vec::new();
    leb(count, &mut functions);
    functions.resize(functions.len() + count, 0x00);
    section(3, &functions, &mut module);
    let mut code = Vec::new();
    leb(count, &mut code);
    for _ in 0..count {
        leb(function.len(), &mut code);
        code.extend(&function);
    }
    section(10, &code, &mut module);
    module
}

/// What `expression`, a JSON text in the page, holds.
async fn json(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    expression: &str,
) -> Option<serde_json::Value> {
    let text = eval(any, ws, cx, pane, expression).await?;
    serde_json::from_str(text.as_str()?).ok()
}

/// On the isolated page the particles are moved by workers, each with
/// its own instance of the module, writing one `SharedArrayBuffer`; and
/// the module's Rust code asked the daemon for the panes through the
/// bridge. Says whether this Chromium offers WebGPU, which the example
/// does not draw with.
pub(super) async fn threads(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut first: Option<u64> = None;
    loop {
        let state = json(any, ws, cx, pane, "JSON.stringify(window.particles)").await;
        let read = state.as_ref().and_then(|s| {
            Some((
                s["threads"].as_u64().filter(|t| *t >= 1)?,
                s["steps"].as_u64()?,
                s["panes"].as_u64().filter(|p| *p >= 1)?,
                s["webgpu"].as_bool()?,
            ))
        });
        if let Some((threads, steps, panes, webgpu)) = read {
            match first {
                // The workers went on moving them after the first reading.
                Some(f) if steps >= f + 10 => {
                    println!(
                        "smoke: web wasm: {threads} workers move its particles in shared memory, and its Rust code asked the bridge for the panes ({panes}); WebGPU is {} here",
                        if webgpu { "offered" } else { "not offered" }
                    );
                    return;
                }
                None => first = Some(steps),
                Some(_) => {}
            }
        }
        if Instant::now() > deadline {
            fail(&format!(
                "the isolated WebAssembly page's workers did not move its particles, or its Rust code did not reach the bridge: {state:?}"
            ));
        }
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
    }
}

/// What a page may use in this Chromium, measured by the example's
/// `limits.html` and printed: how far one module's memory grows, how many
/// workers start, and the time to fetch and compile a module of
/// [`BIG_MODULE_BYTES`] (`web/big.wasm`, written beside the page). These
/// are measurements, not checks: a page that does not finish is said so.
pub(super) async fn limits(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
) {
    let _ = eval(
        any,
        ws,
        cx,
        pane,
        "location.href = 'limits.html?module=big.wasm&workers=32', true",
    )
    .await;
    let deadline = Instant::now() + Duration::from_secs(60);
    let found = loop {
        let state = json(
            any,
            ws,
            cx,
            pane,
            "window.limits && window.limits.done ? JSON.stringify(window.limits) : 'null'",
        )
        .await
        .filter(|s| !s.is_null());
        if let Some(state) = state {
            break state;
        }
        if Instant::now() > deadline {
            let shown = eval(
                any,
                ws,
                cx,
                pane,
                "document.getElementById('out')?.textContent",
            )
            .await;
            println!("smoke: web wasm limits not measured: the page did not finish: {shown:?}");
            return;
        }
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
    };
    let grew = |m: &serde_json::Value| match (m["mib"].as_u64(), m["why"].as_str()) {
        (Some(mib), Some(why)) => format!("{mib} MiB ({why})"),
        (Some(mib), None) => format!("{mib} MiB"),
        _ => format!("nothing ({})", m["why"].as_str().unwrap_or("not asked")),
    };
    println!(
        "smoke: web wasm limits: one module's memory grows to {}, shared memory to {}",
        grew(&found["memory"]),
        grew(&found["shared_memory"])
    );
    let workers = &found["workers"];
    println!(
        "smoke: web wasm limits: {} of {} workers started in {} ms ({} cores)",
        workers["started"], workers["asked"], workers["ms"], workers["cores"]
    );
    let compile = &found["compile"];
    match compile["why"].as_str() {
        Some(why) => println!("smoke: web wasm limits: the large module was not compiled: {why}"),
        None => println!(
            "smoke: web wasm limits: a module of {} bytes is fetched and compiled in {} ms, again in {} ms, and after a reload in {} ms",
            compile["bytes"], compile["first_ms"], compile["again_ms"], compile["reloaded_ms"]
        ),
    }
}
