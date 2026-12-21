# M5: the interfaces

Status: proposed 2026-12-18, waiting for Liam's approval. The look was approved the same day from the sketch canvas ("Mic Time, interface sketch").

## Why

Today the PC side is a terminal tool and the phone shows a test screen. M5 makes both into apps Liam uses every day without a terminal, and that look finished enough to show other people.

## Goals

- A Windows app that lives in the tray, connects to the paired phone by itself, and offers mute, presets and fine-tuning in a small panel.
- The phone app restyled to the sketch: one large Start/Stop with the level dial, Mute, Pair a PC, the paired PCs.
- Light and dark, following the system setting on both.
- Correct on other phones and PC setups, not only Liam's (see Testing).
- Smooth and light on resources (see Performance budgets).

## Non-goals

- Bluetooth and USB (later milestones).
- Our own virtual mic driver (M6).
- An installer and signing (M7). M5 ships a portable build for testing.
- iOS.

## Anti-goals

- Glassmorphism, blur, purple glow, or any accent besides the red "live" light (Liam's rules).
- Real-time audio in the WebView. The WebView only shows state and sends settings.
- A panel that keeps drawing, or keeps the WebView busy, when nobody is looking at it.

## Approaches

| | Approach | Trade-off |
|---|---|---|
| Chosen | Move the PC engine from `mic-cli` into a new library, `mic-pc`, used by both `mic-cli` and the app | One tested copy of the audio path; costs a refactor first |
| Rejected | The app runs `mic-cli.exe` and reads its text output | Quick, but two processes, fragile parsing, replaced later anyway |
| Rejected | Copy the engine into the app | Two copies drift; only one is tested |

## The PC side

**`crates/mic-pc` (new).** Holds what `mic-cli` has now: the receiver (playout, decoding, effects, echo reference), the secure dial and reconnect, discovery, the key store (`%APPDATA%\PhoneMic`, DPAPI), effect settings and presets. Its API is event-shaped so a UI can drive it:

- `Pc::start(config) -> Pc`, `stop()`
- `connect_to(phone)`, or `auto_connect(true)`: watch for the paired phone and connect whenever it appears
- a pairing request carries the six digits; the app answers `confirm(bool)`
- `set_effects`, `set_preset`, `set_muted`, `set_output(device)`
- `status()` snapshot: state (off, searching, pairing, live, muted, error), phone name, peak level, delay, packets lost, output device

`mic-cli` becomes a thin terminal front end on `mic-pc`, and stays the test and measurement tool. Its commands and output do not change.

**`apps/desktop` (new): Tauri 2, React, TypeScript, Vite.**

- Tray icon with four states: off, waiting, live (red dot), muted. Left click opens the panel beside the tray, right click gives Open, Mute, Quit.
- Panel, 380 px wide, as in the sketch: phone and state, mute button with the level dial, delay and quality, presets, Fine-tune (noise removal, gain, gate, echo removal), output device and the one instruction for Discord or WhatsApp.
- Pairing: the code appears in the panel with "It matches" / "It doesn't", and the panel opens by itself for it.
- First run: "Where should your mic go?" with the playback devices, known virtual cables marked as suitable, and nothing chosen for the user.
- Closing the panel hides it; the engine keeps running in the tray. "Start with Windows" is a setting, off by default.
- Settings in the same folder as the key, as today.
- Hanken Grotesk (OFL) bundled with the app, never loaded from the network.

## The phone side

Compose screens restyled to the sketch, the same state machine as now. No engine change beyond what testing finds. The notification keeps Mute and Stop.

## Performance budgets

Measured, not estimated, and recorded in `docs/TESTING.md`. Baselines are taken first from today's `mic-cli` and phone app, so the interfaces are judged by what they add.

| Where | Budget |
|---|---|
| PC, live, panel hidden | No more CPU than `mic-cli connect` plus 0.5% of one core; WebView suspended |
| PC, live, panel open | Meter at most 30 updates a second; total under 3% of one core above baseline |
| PC, memory | Engine process under 60 MB; with WebView2 under 180 MB total |
| PC, audio | Same gap and click counts as `mic-cli` in a 30-minute `selftest` run with the app open |
| Phone, streaming, app open | Under 10% of one core for the app (to be set again after a measurement without a video call: audio alone is about 17%); no janky frames above 1% (`dumpsys gfxinfo`) |
| Phone, streaming, app hidden or screen off | Under 20% of one core; the dial stops drawing. Was 5%: Liam raised it on 2026-12-20 after measuring that capture and encoding alone take about 17% on the A54 while keeping the low delay |
| Phone, memory | Under 150 MB proportional set size |

## Testing

**Phone, beyond the A54.** Android emulators from Google's SDK, the app installed on each, every screen and state captured and compared:

- Small phone, 360 x 640, Android 10 (the oldest supported, API 29)
- Mid phone, 411 x 891, Android 14
- Large phone and a foldable, Android 17
- Tablet, Android 17
- Font size at 130% and 200%, and the largest display size, on the small phone
- Light and dark on each
- The real A54 for audio, performance and the permission prompts

Layout checks: nothing cut off, overlapping or off screen, touch targets at least 48 dp, text contrast 4.5:1.

**PC.** Display scaling at 100%, 125%, 150% and 200%; light, dark and High Contrast; the tray on a second monitor. Windows 10 is required but no Windows 10 machine is available yet: listed as not tested until one is.

**Automated.** `mic-pc` keeps every current test, plus tests for auto-connect and the pairing request. The desktop app gets component tests for state display. The phone gets Compose UI tests for each state.

## Left to the builder

Exact file layout inside `apps/desktop`, the IPC command names, the meter's smoothing, and the tray icon drawing, within the sketch and the rules above.
