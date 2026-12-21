<img src="docs/icon.png" width="96" alt="">

# Mic Time

**Your Android phone, as the microphone for your Windows PC.** Over your own Wi-Fi, encrypted, free and open source.

No headset, or a bad one? Your phone already has a good microphone. Start Mic Time on both, compare a six-digit code once, and Discord, WhatsApp, games and recorders hear your phone.

## Why use it

- **Nothing to pay, ever.** No ads, no time limit, no features held back. Noise removal and the equaliser are included.
- **Nothing leaves your home.** No account, no cloud, no tracking. Sound goes straight from the phone to the PC.
- **Private on shared Wi-Fi.** Everything is encrypted, and a new device gets in only after you confirm the same code on both screens.
- **Fast enough to talk normally.** About 50 to 55 ms from voice to PC on the phone it was measured on. The virtual cable adds more, about 70 ms in our test.
- **Cleans up your voice.** Removes echo from your speakers and steady background noise, and evens out your level. Presets for calls, gaming and recording, or adjust it all yourself.
- **Stays out of the way.** Finds your phone by itself, reconnects by itself, lives in the tray, and can be muted with a hotkey while you are in a game.
- **Honest about breaks.** Settings tells you whether a gap in the sound came from the Wi-Fi or from a busy PC.
- **Open.** Every line is here to read, and the security design is written down.

## This is a beta

It has been used for hours of calls and gaming, but on **one phone (Galaxy A54, Android 17) and one Windows 11 PC**. Expect rough edges elsewhere, and please [report them](../../issues). Known limits:

- Wi-Fi only. Both devices must be on the same network, and guest networks that keep devices apart will not work.
- 64-bit ARM phones with Android 10 or newer. Windows 10 should work but has not been tested.
- You need a **virtual audio cable**: a small driver that gives Windows an extra microphone for Mic Time to speak into. Several free ones exist; Mic Time works with any and installs none itself.
- The Windows program is not signed yet, so Windows may show "Windows protected your PC". Compare the file with `SHA256SUMS.txt` before you choose *Run anyway*.
- Weak Wi-Fi can still cause short breaks. A PC on a network cable, or both devices on 5 GHz, helps.

## Getting started

1. Install a virtual audio cable on the PC.
2. From [Releases](../../releases), download the Windows program and the phone app (`.apk`). Android asks you to allow installing from your browser.
3. On the phone, tap **Pair a PC** and allow the microphone and nearby devices.
4. On the PC, start Mic Time, choose the cable's playback side, and click **Pair a phone**.
5. Check that both screens show the same six digits, and confirm on both.
6. In Discord, WhatsApp or your game, choose the cable's recording side as the microphone.

If Discord cuts your words off, turn on *Automatically determine input sensitivity*.

## Security

What it protects, what it does not, and how to report a problem: [SECURITY.md](SECURITY.md).

## Building

- Rust (stable, MSVC on Windows) and CMake for Opus
- Windows app: Node.js. In `apps/desktop`, run `npm ci`, `npx vite build`, then `npx tauri build --no-bundle`. It writes `target/release/mic-time.exe`.
- Phone app: JDK 21, the Android SDK with NDK 28, and `cargo-ndk`. In `apps/android`, run `gradle :app:assembleRelease`; the Rust engine builds as part of it.
- Tests: `cargo test --workspace`, `npx vitest run` in `apps/desktop`, `gradle :app:testDebugUnitTest` in `apps/android`
- Prefer a terminal? `cargo run --release -p mic-cli -- connect --output "NAME OF YOUR CABLE"` does the same job, and `mic-cli help` lists every option.

A Rust engine shared by phone and PC, a Kotlin app with Jetpack Compose on the phone, and Tauri, React and WASAPI on Windows. Real-time audio never runs in a web view. Design: [docs/DESIGN.md](docs/DESIGN.md). What has been measured and what has not: [docs/TESTING.md](docs/TESTING.md).

What changed in each version: [CHANGELOG.md](CHANGELOG.md).

## Licence

MIT or Apache-2.0, at your choice: [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE). Each release lists the licences of the libraries it contains.
