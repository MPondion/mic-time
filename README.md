# Mic Time

Turns an Android phone into a microphone for a Windows PC, over Wi-Fi. Free and open source. Everything stays on your own network: no accounts, no cloud, no telemetry, no paywalls or time limits.

**Work in progress.** It works end to end for its developer. The Windows app is new and has not been used in a real call yet, and there is no installer.

## What it does

- Streams the phone's microphone to the PC with Opus, about 25 to 50 ms from voice to PC
- Pairs once with a six-digit code shown on both screens, then encrypts everything (Noise XX)
- Finds the phone on the Wi-Fi by itself
- Cleans the sound on the PC: echo removal, noise suppression, automatic level, gate, EQ, all adjustable, with presets for calls, gaming and recording
- Plays into a virtual audio cable, which apps like Discord and WhatsApp then use as a microphone

## Trying it today

You need Windows 10 or 11, a virtual audio cable (any you like), and an Android 10 or newer phone.

1. Build and install the phone app from `apps/android`, then tap **Start** and **Pair a PC**.
2. Build the Windows app (see Building) and start `target/release/mic-time.exe`. It lives in the tray. Choose your cable, then **Pair a phone**.
3. Check that both screens show the same code, and confirm on both.
4. Pick the cable's other end as the microphone in your call app.

Prefer a terminal? `cargo run --release -p mic-cli -- connect --output "CABLE Input"` does the same job, and `mic-cli help` lists every option and sound setting.

## Building

- Rust (stable, MSVC on Windows) and CMake for Opus
- For the Windows app: Node.js. In `apps/desktop`, run `npm ci`, `npx vite build`, then `npx tauri build --no-bundle`
- For the phone app: JDK 21, the Android SDK with NDK 28, and `cargo-ndk`; the Rust engine builds as part of the Gradle build
- Tests: `cargo test --workspace`

## How it is built

A Rust engine shared by phone and PC, a Kotlin app with Jetpack Compose on the phone, and Tauri, React and WASAPI on Windows. Real-time audio never runs in a web view. Design: [docs/DESIGN.md](docs/DESIGN.md). What has been measured and what has not: [docs/TESTING.md](docs/TESTING.md).

## Licence

MIT or Apache-2.0, at your choice: [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE).
