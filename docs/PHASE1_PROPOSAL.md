# Phase 1 proposal: Android-to-Windows microphone

Status: **approved by Liam, 2026-12-17**, with our own virtual mic added. `DESIGN.md` is the detailed version and wins where the two differ. Updated the same day with Liam's first answers. Nothing is built or measured. Latency figures marked "estimate" are budgets to test, not results.

## Agreed with Liam, 2026-12-17

- **Use:** WhatsApp and Discord calls on the PC, gaming, sometimes recording. Live voice comes first.
- **Free, always:** no session limit and no paid features. Noise suppression and EQ are included for everyone.
- **Quality picker** (Low / Balanced / High) replaces the sample-rate picker.
- **Wi-Fi is the priority.** USB and Bluetooth come after the first public Wi-Fi version.
- **Later:** Google Play release, then possibly iOS.

## 0. Prior art

[AndroidMic](https://github.com/teamclouday/AndroidMic) already covers much of this brief: Rust desktop app, Kotlin phone app, TCP/UDP/ADB/USB accessory, RNNoise and SpeexDSP, about 1,800 stars, commits this week. It is **GPL-3.0**, so none of its code can go into an MIT/Apache project. We can learn from its behaviour and issue tracker only.

Where a new project can be clearly better:

| Gap | AndroidMic today | Ours |
|---|---|---|
| Windows buffer size | Uses cpal, which has no small-buffer shared mode | Small-buffer shared mode through `IAudioClient3` |
| USB setup | Needs ADB debugging, or Zadig to replace a driver | One toggle on the phone, no driver |
| Pairing and encryption | Not mentioned in its readme | Required, always on |
| Windows firewall | Readme tells users to allow inbound access | PC dials out, so no inbound rule should be needed |

## 1. Recommended stack

Versions are current as of 2026-12-17.

| Part | Choice | Licence | Why |
|---|---|---|---|
| Desktop shell | Tauri 2.13, React, TypeScript | MIT/Apache | Agreed. Tauri 3 is alpha, so pin to 2 |
| Windows playback | `wasapi` 0.28 | MIT | Exposes `IAudioClient3`. cpal 0.18.2 does not (checked in its source) |
| Phone capture | AAudio from Rust, `AudioRecord` as fallback | - | Audio never crosses JNI. The `oboe` crate has had no release since March 2024 |
| Codec | libopus through `opusic-c` 1.6 | BSD-3 | Tracks libopus 1.6. Needs CMake to build |
| Noise suppression | `nnnoiseless` 0.5 (RNNoise) | BSD-3 | Pure Rust, light |
| Resampling and drift | `rubato` | MIT/Apache | Ratio can change while running |
| Ring buffer | `rtrb` | MIT/Apache | Lock-free, safe on audio threads |
| Encryption | `snow` (Noise protocol) | MIT/Apache | Has a stateless mode suited to UDP. No formal audit |
| Kotlin to Rust | `uniffi` | MPL-2.0 | Generated bindings. File-level copyleft, compatible with MIT/Apache |

**Project licence:** MIT OR Apache-2.0. Nothing above blocks it. `cargo-deny` should enforce this in CI.

## 2. Repository structure

```
crates/
  mic-core/       packet format, jitter buffer, drift control, levels, stats (no OS code)
  mic-codec/      Opus and PCM behind one trait
  mic-dsp/        high-pass, gate, noise suppression, EQ, gain, limiter
  mic-net/        handshake, encryption, session, Transport trait
  mic-win/        WASAPI playback, endpoint list, Windows Bluetooth
  mic-android/    AAudio capture, UniFFI surface
  mic-cli/        headless receiver and test-signal sender
apps/
  desktop/        Tauri + React
  android/        Kotlin + Compose
docs/
```

`mic-cli` comes first. It proves the audio path before any UI exists and stays as the latency and soak-test tool.

## 3. Audio engine

```
PHONE  mic > AAudio callback > ring > encode thread > encrypt > send
PC     receive > decrypt > jitter buffer > decode/conceal > DSP > drift resampler > ring > WASAPI
```

1. **48 kHz mono float internally, everywhere.** Convert only at the device edge.
2. **Clock drift correction is mandatory.** Phone and PC clocks differ slightly. At 50 parts per million, that is about 180 ms of added delay or repeated dropouts per hour. The PC watches buffer depth and nudges the resampling ratio by tiny amounts.
3. **Audio callbacks never allocate, lock, log or do I/O.** They only touch the ring buffer.
4. **The jitter buffer adapts.** It grows on late packets and shrinks slowly. Presets set its limits.
5. **Opus in low-delay mode, 10 ms frames by default** (5 ms for the low-latency preset). Lost packets are concealed by the decoder. Opus FEC does not work in low-delay mode, so the Stable preset sends each frame twice instead (see `DESIGN.md`, section 4).

### Quality setting (agreed)

Opus does not support 44.1 kHz, and resampling to it only to resample back loses quality. The sample-rate picker is replaced with **Quality** (Low 16 kHz, Balanced 24 kHz, High 48 kHz). Windows endpoints running at 44.1 kHz still work, through conversion at the output.

## 4. Android and Rust

- **Kotlin owns** permissions, the foreground service, notification, Wi-Fi lock, Bluetooth sockets, discovery advertising and UI.
- **Rust owns** capture, encoding, encryption and sending.
- The boundary is small: `start(config)`, `stop()`, `set_config()`, and a state callback about 20 times a second. No audio buffers cross it. The Bluetooth socket is the one exception: it passes small encoded packets.
- Build with `cargo-ndk` and NDK r28 or newer, which aligns libraries for 16 KB pages by default.
- Minimum Android 10. Target API 36 first: from API 37 the app must request local-network permission.

### Platform limits that shape the design

- **The mic service must be started from a visible screen.** Android blocks starting it from the background, on boot, or on reconnect. So the PC cannot remotely switch on the phone's mic. You tap Start, the service stays alive, and reconnection happens inside it.
- **Low-latency Wi-Fi mode works only with the screen on and the app in front.** The old screen-off alternative was deprecated in API 34 and now maps to the same lock. Screen-off Wi-Fi may therefore have more jitter. Steady sending may keep the radio awake, but that must be measured on the A54.

## 5. Tauri and Rust

- The engine runs on its own native threads inside the Tauri process. Commands go in; state events come out.
- Level meters use a Tauri channel at about 20 Hz and carry numbers only.
- Closing to tray destroys the window, which should free the WebView's memory. The engine keeps running.
- Use Tauri's plugins for autostart and single instance, and its built-in tray.

## 6. Windows audio routing

- List playback endpoints with friendly names and label known virtual cables, for example "CABLE Input: appears in Discord as CABLE Output".
- Save the endpoint's ID, not its name. If it disappears, pause and resume when it returns. Never fall back silently to speakers, because that could play the mic aloud.
- Open in shared mode with the smallest period the driver reports, falling back to the normal 10 ms. Microsoft's built-in HD Audio driver supports 2.66 to 10 ms. What VB-CABLE reports is unknown until tested.
- Exclusive mode: investigate later. It locks other apps out of the endpoint.

## 7. Transports

**One rule covers all of them: the phone listens and the PC dials.** This fits the Android start rule and should avoid a Windows firewall prompt.

### Wi-Fi: high confidence
TCP for control, UDP for audio, one small packet header with sequence number and timestamp. Full RTP adds nothing because no third party needs to interoperate. The phone advertises over mDNS, with manual IP entry as backup.

### USB

| Option | User effort | Verdict |
|---|---|---|
| **USB tethering** | Turn on one phone toggle | **First of the USB options, after Wi-Fi.** No custom driver and it reuses the Wi-Fi transport. Risk: Windows may route internet through the phone, so this needs testing |
| ADB forwarding | Developer options and USB debugging | Second, as an advanced option. Needed for development anyway |
| Android Open Accessory | Nothing, ideally | Best experience, but field reports say Windows binds no driver by itself. Conflicts with the rule about not replacing drivers. Revisit after v1 |

### Bluetooth: feasible, not low latency
Classic RFCOMM with Opus at 32 to 64 kbps. BLE is not recommended. RFCOMM is a reliable stream, so one delay holds up everything behind it. The sender must drop stale audio rather than queue it. I found no trustworthy phone-to-PC latency measurements; my estimate is 60 to 150 ms. Wi-Fi and Bluetooth headphones on the same adapter may make it worse.

## 8. Noise suppression

| Engine | Added delay | Verdict |
|---|---|---|
| **RNNoise** (`nnnoiseless`) | About 10 ms, up to 20 with framing | **Default** |
| WebRTC NS (`sonora`, a pure Rust port) | To be measured | Compare in testing, also a source for auto gain |
| DeepFilterNet | About 40 ms | Optional later "strong" mode. Breaks the low-latency target; its Rust crate has had no release since 2022 |
| ONNX Runtime | Depends on model | Skip for now: large dependency, no clear gain |

**Run it on the PC, not the phone.** It saves phone battery and makes before/after comparison instant. The cost is spending some bitrate on noise. The module is shared, so it can move later.

Order: high-pass, noise suppression, gate, EQ, gain, limiter. The EQ has simple voice presets plus adjustable bands. Android's own voice processing should be off by default, so audio is not processed twice.

## 9. Expected performance

Estimated budget in milliseconds:

| Stage | Wi-Fi | USB tethering |
|---|---|---|
| Phone capture | 5-20 | 5-20 |
| Opus frame and lookahead | 7.5-12.5 | 7.5 |
| Network | 2-8 | 1-2 |
| Jitter buffer | 10-25 | 5-10 |
| Windows output | 3-10 | 3-10 |
| **Total, noise suppression off** | **about 28-76** | **about 22-50** |
| With RNNoise | add 10-20 | add 10-20 |

- **Wi-Fi at 20-50 ms** is reachable on a good network with noise suppression off.
- **USB at 10-30 ms** is the optimistic end. Reaching it depends on the A54's capture path.
- The virtual cable and Discord add their own delay on top, outside our control.
- Measurement: play a click, record it through a direct reference and through the app, and compare. Internal timestamps then break the total down by stage.

### Main risks

| Risk | How we find out |
|---|---|
| A54 may not offer fast capture | Test in the first week of the prototype |
| Jitter with the screen off | One-hour screen-off run |
| Samsung kills the service | Overnight run, with and without battery exemption |
| VB-CABLE rejects small buffers | Query it from `mic-cli` |
| Encryption design mistakes | Standard Noise pattern, no custom cryptography, written threat model |

### Pairing and encryption
Noise XX handshake. Both screens show the same six digits and you confirm on each. The code exchange includes a commitment step so an attacker cannot search for a matching code. Keys are then remembered, and unknown devices are refused.

### Google Play and iOS
- **Google Play:** personal accounts created after 13 November 2023 must run a closed test with at least 12 testers for 14 days in a row before public release. Community sources give a one-time $25 fee.
- **iOS:** the Rust core and UniFFI bindings can be reused, since UniFFI also generates Swift. The app itself would be new Swift code. Apple allows recording to continue in the background if it started in the foreground, but developers report cut-offs. Building needs a Mac or a hosted Mac service. Not in v1; we only keep the shared crates free of Android code.
- **Other people's PCs:** they also need a virtual cable. VB-Audio's licensing page allows VB-CABLE to be shipped with an app if its origin and donationware status are shown. **Decided: we do not ship another audio brand.** The app lets you pick any installed device or install our own virtual mic. See `DESIGN.md`, section 7.

### Release friction
- **Android:** developer verification started on 30 September 2026 in Brazil, Indonesia, Singapore and Thailand, with global rollout in 2027. A free limited account covers up to 50 devices. A public APK will eventually need full verification, or users must go through Android's advanced install flow.
- **Windows:** an unsigned installer is likely to trigger a SmartScreen warning.

## 10. Roadmap

| Milestone | Done when |
|---|---|
| **M0 Tools** | Rust, JDK, Android SDK/NDK installed; empty apps build; CI green |
| **M1 PC audio path** | `mic-cli` plays a generated network stream into CABLE Input for one hour with stable delay |
| **M2 Phone to PC** | A54 voice reaches Discord over Wi-Fi; latency measured |
| **M3 Secure link** | Pairing, encryption, discovery, reconnect |
| **M4 Sound** | Noise suppression, EQ, quality presets, gain, gate, limiter |
| **M5 Interfaces** | Both UIs, designed with you from references first |
| **M6 First public release, Wi-Fi** | Soak tests, Windows 10 and 11, installer, APK, docs, Play closed test |
| **M7 USB** | Tethering, then ADB |
| **M8 Bluetooth** | RFCOMM, benchmarked |
| **Later** | iOS study |

Security moves ahead of features because the packet format depends on it. Until M3, the prototype is unencrypted and for your own network only.

## Your PC today

- Windows 11, Wi-Fi 6. VB-CABLE works (a second, broken copy shows error code 10). AudioRelay's virtual devices are present.
- A VoiceMeeter folder exists, but no VoiceMeeter endpoints are visible, so it needs checking before we test with it.
- Present: Node 26, Git, Visual Studio C++ build tools with CMake.
- Missing: Rust, JDK, Android Studio/SDK/NDK, ADB. About 40 GB is free, so space is worth watching.

## Sources

- [Google Play: testing requirements](https://support.google.com/googleplay/android-developer/answer/14151465)
- [Apple: background recording](https://developer.apple.com/forums/thread/770556)
- [VB-Audio: licensing](https://vb-audio.com/Services/licensing.htm)
- [Microsoft: low-latency audio](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/low-latency-audio)
- [Android: foreground service start limits](https://developer.android.com/develop/background-work/services/fgs/restrictions-bg-start)
- [Android: local network permission](https://developer.android.com/privacy-and-security/local-network-permission)
- [Android: WifiManager locks](https://developer.android.com/reference/android/net/wifi/WifiManager)
- [AOSP: Wi-Fi low-latency mode](https://source.android.com/docs/core/connect/wifi-low-latency)
- [Android: 16 KB page sizes](https://developer.android.com/guide/practices/page-sizes)
- [Android: developer verification](https://developer.android.com/developer-verification)
- [AOSP: Open Accessory](https://source.android.com/docs/core/interaction/accessories/aoa)
- [Field report: accessory mode on Windows](https://github.com/FerdinandoConte/vetro/pull/13)
- [cpal 0.18.2](https://docs.rs/crate/cpal/0.18.2)
- [opusic-c](https://docs.rs/crate/opusic-c/)
- [snow](https://docs.rs/crate/snow/latest)
- [nnnoiseless](https://github.com/jneem/nnnoiseless)
- [DeepFilterNet paper](https://arxiv.org/pdf/2305.08227)
- [RNNoise latency comparison](https://www.forasoft.com/learn/ai-for-video-engineering/articles-ai/real-time-noise-suppression-krisp-rnnoise-deepfilternet)
- [Tauri releases](https://github.com/tauri-apps/tauri/releases)
