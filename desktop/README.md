# ManthanHR desktop app (Tauri 2)

The desktop app is the same web app in a native window for Windows, macOS
and Linux. It asks for your company's ManthanHR server address on first
start, like the phone app. Saving exports uses the system "Save as" window,
and links to mail or other websites open in your own browser or mail app.

## Build

You need Rust, Node 20+ and the Tauri system libraries for your platform
(see https://tauri.app/start/prerequisites/). Then:

```
npm --prefix ../web install      # once, in a folder that allows symlinks
cargo install tauri-cli --version "^2" --locked
cd desktop/src-tauri
cargo tauri build
```

`cargo tauri build` builds the web app first and puts the installers in
`desktop/src-tauri/target/release/bundle/`.

For development, run `npm --prefix web run dev` in one terminal and
`cargo tauri dev` in `desktop/src-tauri` in another.

## What was checked

- Built on Linux (webkit2gtk 4.1) and opened: it shows the "Connect to your
  server" screen with the ManthanHR logo.
- Not checked yet: a camera call inside the desktop window, and builds on
  Windows and macOS. On macOS, camera and microphone prompts need
  `NSCameraUsageDescription` and `NSMicrophoneUsageDescription` in an
  `Info.plist` next to `tauri.conf.json`.
- The LiveKit server that video calls use runs on a server or VPS, not inside
  this app.
