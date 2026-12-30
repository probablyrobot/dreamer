# dreamer-app-protocol

Build a native [Dreamer](https://github.com/probablyrobot/dreamer) app
in a separate process. This crate defines the JSON lines your program
exchanges with the app host over standard streams. Publish a view,
handle input, and call the workbench API under the app's grant.

Most programs use it through [`dreamer-sdk`](https://crates.io/crates/dreamer-sdk).
See the [app protocol](https://github.com/probablyrobot/dreamer/blob/main/docs/app-protocol.md).

Licensed under Apache-2.0.
