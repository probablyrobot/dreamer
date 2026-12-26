// One worker of the particles page on an isolated page: its own instance
// of the Rust module, moving its part of the particles and writing them
// into the buffer the page shares.
import init, { Slice } from "./pkg/particles.js";

let slice = null, out = null;

onmessage = async ({ data }) => {
  if (data.buffer) {
    await init();
    slice = new Slice(data.count, data.seed);
    // x, y, speed for each particle: 12 bytes.
    out = new Float32Array(data.buffer, data.start * 12, data.count * 3);
    postMessage("ready");
  } else {
    slice.step(data.dt, out);
    postMessage("done");
  }
};
