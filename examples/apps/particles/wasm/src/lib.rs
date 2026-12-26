//! The page's program: particles moved here, in WebAssembly, and drawn
//! as points with WebGL2.
//!
//! On one thread the page's script makes a `Field` and calls
//! `Field::frame` from `requestAnimationFrame`. On a cross-origin
//! isolated page (`[web] isolated = true`) the particles are moved by
//! workers instead: each has its own instance of this module and a
//! `Slice` of the particles, and writes its positions into one
//! `SharedArrayBuffer` that `Field::draw` draws from.
//!
//! `panes` asks the daemon for the number of panes through the page's
//! bridge, with the records of `dreamer.rs`.

mod dreamer;

use wasm_bindgen::prelude::*;
use web_sys::{HtmlCanvasElement, WebGl2RenderingContext as Gl, WebGlProgram, WebGlShader};

const VERTEX: &str = "#version 300 es
in vec2 at;
in float speed;
out float heat;
void main() {
    heat = speed;
    gl_Position = vec4(at, 0.0, 1.0);
    gl_PointSize = 2.0;
}";

const FRAGMENT: &str = "#version 300 es
precision mediump float;
in float heat;
out vec4 color;
void main() {
    color = vec4(mix(vec3(0.25, 0.55, 1.0), vec3(1.0, 0.75, 0.3), heat), 1.0);
}";

/// A small generator: the same field every time, with no clock or
/// entropy asked of the page.
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// Particles and how they move: x, y, speed for each, and its velocity.
struct Swarm {
    /// x, y, speed for each particle: what the points are drawn from.
    points: Vec<f32>,
    /// vx, vy for each particle.
    velocity: Vec<f32>,
}

impl Swarm {
    fn new(count: usize, seed: u32) -> Swarm {
        let mut rng = Rng(0x9e37_79b9 ^ seed.wrapping_mul(0x85eb_ca6b));
        let mut points = Vec::with_capacity(count * 3);
        let mut velocity = Vec::with_capacity(count * 2);
        for _ in 0..count {
            points.extend([rng.next() * 2.0 - 1.0, rng.next() * 2.0 - 1.0, 0.0]);
            velocity.extend([rng.next() - 0.5, rng.next() - 0.5]);
        }
        Swarm { points, velocity }
    }

    /// Move every particle by `dt` seconds, around a centre that pulls
    /// them.
    fn step(&mut self, dt: f32) {
        let dt = dt.min(0.05);
        for (p, v) in self
            .points
            .chunks_exact_mut(3)
            .zip(self.velocity.chunks_exact_mut(2))
        {
            let (x, y) = (p[0], p[1]);
            let pull = 0.6 / (x * x + y * y + 0.05);
            v[0] += (-x * pull - y * 0.8) * dt;
            v[1] += (-y * pull + x * 0.8) * dt;
            v[0] *= 0.999;
            v[1] *= 0.999;
            p[0] = x + v[0] * dt;
            p[1] = y + v[1] * dt;
            p[2] = (v[0] * v[0] + v[1] * v[1]).sqrt().min(1.0);
        }
    }
}

/// The canvas and what draws on it, and the particles when this thread
/// moves them itself.
#[wasm_bindgen]
pub struct Field {
    gl: Gl,
    swarm: Swarm,
    frames: u32,
}

#[wasm_bindgen]
impl Field {
    /// A field of `count` particles on `canvas`; none of its own when
    /// workers move them (`draw`).
    #[wasm_bindgen(constructor)]
    pub fn new(canvas: HtmlCanvasElement, count: u32) -> Result<Field, JsValue> {
        let gl: Gl = canvas
            .get_context("webgl2")?
            .ok_or("this page has no WebGL2")?
            .dyn_into()?;
        let program = program(&gl)?;
        gl.use_program(Some(&program));
        let buffer = gl.create_buffer().ok_or("no buffer")?;
        let array = gl.create_vertex_array().ok_or("no vertex array")?;
        gl.bind_vertex_array(Some(&array));
        gl.bind_buffer(Gl::ARRAY_BUFFER, Some(&buffer));
        let at = gl.get_attrib_location(&program, "at") as u32;
        let speed = gl.get_attrib_location(&program, "speed") as u32;
        gl.enable_vertex_attrib_array(at);
        gl.vertex_attrib_pointer_with_i32(at, 2, Gl::FLOAT, false, 12, 0);
        gl.enable_vertex_attrib_array(speed);
        gl.vertex_attrib_pointer_with_i32(speed, 1, Gl::FLOAT, false, 12, 8);
        Ok(Field {
            gl,
            swarm: Swarm::new(count as usize, 0),
            frames: 0,
        })
    }

    /// The number of particles this thread moves.
    pub fn count(&self) -> u32 {
        (self.swarm.points.len() / 3) as u32
    }

    /// Frames drawn so far.
    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// Move every particle by `dt` seconds and draw them on a canvas of
    /// `width` by `height` pixels.
    pub fn frame(&mut self, dt: f32, width: u32, height: u32) {
        self.swarm.step(dt);
        // One copy of the points into the page's memory, then to the GPU.
        let points = js_sys::Float32Array::from(self.swarm.points.as_slice());
        self.draw(&points, width, height);
    }

    /// Draw `points` (x, y, speed for each particle): the shared memory
    /// the workers write, on an isolated page.
    pub fn draw(&mut self, points: &js_sys::Float32Array, width: u32, height: u32) {
        let gl = &self.gl;
        gl.viewport(0, 0, width as i32, height as i32);
        gl.clear_color(0.07, 0.07, 0.09, 1.0);
        gl.clear(Gl::COLOR_BUFFER_BIT);
        gl.buffer_data_with_array_buffer_view(Gl::ARRAY_BUFFER, points, Gl::DYNAMIC_DRAW);
        gl.draw_arrays(Gl::POINTS, 0, (points.length() / 3) as i32);
        self.frames += 1;
    }
}

/// A worker's part of the particles: moved in the worker's own instance
/// of this module, and written into the memory the page shares.
#[wasm_bindgen]
pub struct Slice {
    swarm: Swarm,
}

#[wasm_bindgen]
impl Slice {
    /// `count` particles; `seed` tells one worker's from another's.
    #[wasm_bindgen(constructor)]
    pub fn new(count: u32, seed: u32) -> Slice {
        Slice {
            swarm: Swarm::new(count as usize, seed),
        }
    }

    /// Move the particles by `dt` seconds and write them to `out`, this
    /// worker's part of the shared memory.
    pub fn step(&mut self, dt: f32, out: &js_sys::Float32Array) {
        self.swarm.step(dt);
        out.copy_from(&self.swarm.points);
    }
}

/// The number of panes, asked of the daemon through the page's bridge
/// under the app's grant (`tmux.topology` in its capabilities).
#[wasm_bindgen]
pub async fn panes() -> Result<u32, JsValue> {
    let topology = dreamer::tmux::topology(&dreamer::TopologyParams::default()).await?;
    Ok(topology.panes.len() as u32)
}

fn shader(gl: &Gl, kind: u32, source: &str) -> Result<WebGlShader, JsValue> {
    let s = gl.create_shader(kind).ok_or("no shader")?;
    gl.shader_source(&s, source);
    gl.compile_shader(&s);
    if gl
        .get_shader_parameter(&s, Gl::COMPILE_STATUS)
        .as_bool()
        .unwrap_or(false)
    {
        Ok(s)
    } else {
        Err(gl.get_shader_info_log(&s).unwrap_or_default().into())
    }
}

fn program(gl: &Gl) -> Result<WebGlProgram, JsValue> {
    let p = gl.create_program().ok_or("no program")?;
    gl.attach_shader(&p, &shader(gl, Gl::VERTEX_SHADER, VERTEX)?);
    gl.attach_shader(&p, &shader(gl, Gl::FRAGMENT_SHADER, FRAGMENT)?);
    gl.link_program(&p);
    if gl
        .get_program_parameter(&p, Gl::LINK_STATUS)
        .as_bool()
        .unwrap_or(false)
    {
        Ok(p)
    } else {
        Err(gl.get_program_info_log(&p).unwrap_or_default().into())
    }
}
