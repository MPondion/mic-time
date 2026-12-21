# Design: phone microphone for Windows

Status: **in use, 2026-12-17.** Liam chose to start coding before a line-by-line review, so anything here can still change. "My call" marks choices Liam has not explicitly made. Background and sources: `PHASE1_PROPOSAL.md`.

## 1. Intent

Liam has no PC microphone and wants to use his phone for WhatsApp and Discord calls on the PC, gaming, and some recording. AudioRelay does the job but charges for noise suppression and EQ and limits session length. This app does it free, with no limits, and simply enough for other people to use later.

**Goals**
- Natural-sounding voice with low delay over Wi-Fi, for hours at a time.
- Tap Start on the phone and the PC connects by itself.
- A new user gets a working microphone without hunting for audio drivers.

**Not in the first release:** USB, Bluetooth, iOS, phone-to-phone, using the PC as the phone's mic.

**Would count as failure:** delay that grows over time, robotic voice, the mic playing out of the speakers, a stranger on the network hearing audio, or any paywall.

## 2. Approaches considered

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Overall shape | Shared Rust engine with native apps | Fork AndroidMic: quickest, but GPL-3.0 and its design becomes ours. WebRTC: handles much of this, but is a huge dependency and hard to tune for low delay |
| Who connects | Phone listens, PC dials | PC listens: needs an inbound firewall rule |
| Windows output | Any playback device, plus our own driver later | Only our driver: blocked until signing is solved. Only other brands' cables: poor setup for new users |
| Noise suppression | On the PC | On the phone: uses battery and makes tuning harder |

## 3. What the user sees

**First time**
1. PC app opens: "Where should your mic go?" It lists devices, with known virtual cables marked as suitable.
2. Phone app asks for microphone and notification permission, then you tap **Start**.
3. The phone appears on the PC. Click it. Both screens show the same six digits. Confirm on both.
4. The PC shows the level meter and one instruction: "In Discord or WhatsApp, choose **CABLE Output** as your microphone", naming whatever device applies.

**Every time after:** tap Start on the phone. The PC connects by itself.

**Phone states**

| State | Mic | Notification |
|---|---|---|
| Off | Closed | None |
| Waiting for PC | Closed | "Ready for <PC>" with Stop |
| Live | Open | "Mic is live on <PC>" with Mute and Stop |

Mute on both sides is my call: calls and games need it.

The look of both apps is not decided here. Liam approves a visual prototype before either interface is built. The engine comes first.

## 4. Audio

**Phone:** AAudio capture, 48 kHz mono. Request low latency and exclusive mode, then accept what the phone gives and report it. Use the voice-recognition input preset, which usually has the least processing. Fall back to `AudioRecord` if the stream fails or glitches.

**Codec:** Opus, low-delay mode. Starting values, to be tuned by listening:

| Quality | Audio bandwidth | Bitrate |
|---|---|---|
| Low | 8 kHz (16 kHz sampling) | 32 kbps |
| Balanced (default) | 12 kHz (24 kHz sampling) | 64 kbps |
| High | 20 kHz (48 kHz sampling) | 96 kbps |

Advanced setting: uncompressed 16-bit PCM, at about 770 kbps. Stereo waits until mono is proven, because voice calls gain nothing from it.

| Delay preset | Frame | Buffer range | Extra protection |
|---|---|---|---|
| Low latency | 5 ms | 5-30 ms | None |
| Normal (default) | 10 ms | 10-60 ms | None |
| Stable | 10 ms | 40-150 ms | Each packet repeats the previous frame |

Repeating a frame replaces Opus FEC, which does not work in low-delay mode. It costs little on Wi-Fi and keeps one encoder mode for every preset.

**PC chain:** jitter buffer, decode or conceal, high-pass, echo cancellation, steady-noise removal, noise suppression, gate, EQ, gain, automatic level, limiter, drift resampler, WASAPI.

- The limiter is always on. Every other effect can be switched off.
- Built in `mic-dsp`. Every setting can change while audio plays, handed to the audio thread without locks. Values are clamped to safe ranges.
- Noise suppression (RNNoise) adds 10 ms of delay, and none when switched off. With 5 ms frames it adds 15 ms. Strength mixes in the original sound, lined up exactly.
- Measured: RNNoise cuts rumble by 60 dB and pink noise by 12 dB, but even white hiss by only 2 dB. Steady-noise removal covers hiss.
- **Echo cancellation** (added 2026-12-17, after Liam heard his speakers loop back): WebRTC's AEC3 through `sonora`. The PC records what its default output plays (WASAPI loopback, never our own output) and removes it from the phone's sound. The speaker sound stays in memory on the PC and is used only while connected. Measured in tests: echo down 36 dB, the user's voice untouched, works up to 600 ms of speaker delay (Bluetooth). Turn it off with headphones.
- **Steady-noise removal:** WebRTC's spectral noise suppressor, also from `sonora`, levels off to max. It learns the noise continuously. Measured: white hiss down 21 dB on high.
- **Background learning:** the room's level is the quietest moment of the last 4 seconds, ignoring digital silence. Speech counts only when RNNoise hears a voice, it is 6 dB above the room, and its level swings by 12 dB within 2 seconds as syllables do. A fan switching on fools RNNoise's voice detector; the swing check catches it.
- Automatic level aims for -20 dBFS while you talk, at most 24 dB of boost, and adjusts only on speech. Liam confirmed it ended Discord cutting out.
- Echo cancellation, steady-noise removal and voice detection work in 10 ms blocks, so 5 ms frames add 5 ms when any of them is on. The chain costs about 0.15 ms per 10 ms frame.
- EQ: five adjustable bands and a few voice presets.
- Before/after comparison: one button bypasses all effects.
- **Drift control:** average the buffer depth over several seconds and adjust the resampling ratio, limited to plus or minus 0.2%, which is too small to hear as a pitch change.
- If the buffer grows past its range after a stall, drop audio during silence where possible. Delay must never stay high.

**Threads on the PC:** network, and WASAPI output (event-driven, at Windows' "Pro Audio" priority). The output thread also decodes: that takes under 0.2 ms, and dropping a separate engine thread removes a buffer. Two device periods stay queued, because VB-CABLE sometimes takes two at once. Audio callbacks on both devices never allocate, lock, log or wait.

## 5. Connection

**Discovery:** while Waiting or Live, the phone advertises over mDNS. The PC browses with Windows' own DNS-SD service rather than opening its own port, to avoid firewall trouble. Manual address entry always works.

**Session**
1. PC opens TCP to the phone and they run the Noise XX handshake.
2. The phone checks the PC's key against its saved PCs. Unknown keys are refused unless pairing is open.
3. They exchange versions and agree audio settings over TCP.
4. PC sends an encrypted UDP probe every second. The phone sends audio to the address the newest valid probe came from.
5. No valid packets for three seconds means the link is lost.

**Audio packet**

| Part | Field | Size |
|---|---|---|
| Clear | Type | 1 byte |
| Clear | Session ID | 4 bytes |
| Clear | Counter, used as the encryption nonce | 8 bytes |
| Encrypted | Type again, codec, flags | 3 bytes |
| Encrypted | Frame number | 4 bytes |
| Encrypted | Capture time, in 48 kHz samples | 4 bytes |
| Encrypted | Audio, and the repeated frame if used | variable |
| Tag | Authentication tag | 16 bytes |

- Packets stay under 1,200 bytes, so PCM uses frames of 10 ms or less and is never repeated.
- TCP and UDP share session keys, so their counters must never overlap. Control messages set the counter's top bit; audio never does.
- The clear header (kind, session, counter) is passed to ChaCha20-Poly1305 as additional data, so it is authenticated too. This replaced the earlier plan of repeating the type inside.
- **Built 2026-12-17 in `mic-link`:** `Noise_XX_25519_ChaChaPoly_BLAKE2s` from `snow` 0.10 (pure Rust resolver only). TCP and UDP both on port 47801. The phone keeps one session; a new connection from the same PC replaces it, another PC gets `Busy`. Datagrams carry the `mic-net` hello, status and audio packet inside. Sealing adds 29 bytes, so the inside is limited to 1,171 bytes.
- **Discovery, built 2026-12-17:** the phone announces `_mictime._tcp` with Android's NsdManager while the app runs, with TXT `id` (its fingerprint) and `v`. The PC searches through Windows' own DNS-SD service (`DnsServiceBrowse`, then `DnsServiceResolve` when no address came with the answer), so the PC tool opens no port and the firewall does not ask. `connect` without `--phone` calls the paired phone it finds, or the only phone found when none is paired. Announced addresses that are not local are refused. Typing the address always still works, for networks that block mDNS.
- Android 17: the app targets API 37 and asks for `ACCESS_LOCAL_NETWORK` (Nearby devices group) at Start, because accepting the PC's connection, UDP and NsdManager all need it. The system picker alternative does not fit, since the phone is the side being found.
- The receiver rejects repeated counters using a sliding window of 1,024.
- Every length and value is range-checked before use.

**Reconnecting:** the PC retries after 0.5, 1, 2, then every 5 seconds, and at once when the phone reappears in discovery. The phone's service stays alive in Waiting, because Android will not let it restart from the background.

## 6. Pairing and privacy

1. The phone opens pairing for two minutes, only when you ask.
2. After the handshake, the PC sends a hash of a random number, the phone sends its own random number, then the PC reveals the first.
3. Both derive six digits from those numbers and the handshake hash. An attacker in the middle gets one guess in a million, because the hash locks the PC's number before the phone's is known.
4. Both people confirm. Three failures close pairing.

- Private keys are protected by Android Keystore on the phone and Windows DPAPI on the PC.
- Saved devices can be renamed or forgotten on either side.
- No accounts, telemetry or cloud. Logs never contain audio or keys.
- Known limit: someone on the same network who connects to the phone can learn its public key, so could recognise the phone again. They cannot hear audio.

## 7. Getting audio into other apps

**Output choice (first release).** The app lists every playback device and remembers the choice by ID. Virtual devices are marked as suitable. Physical speakers are allowed only after a warning that you will hear yourself. If the device disappears, output stops and resumes when it returns. It never moves to another device by itself.

**Our own virtual mic.** An **Install virtual mic** button adds one driver carrying our app's name. It is a separate project with its own milestone.

- **How it works:** it adds a paired playback device and microphone. The app plays into one and other apps record from the other. The app treats it like any cable, so no special code path is needed and the driver has no extra channel for attackers to reach.
- **Why a driver at all:** I found no supported way to create a Windows microphone without kernel code.
- **Starting point:** Microsoft's Simple Audio Sample (MS-PL) or the MIT-licensed [Virtual Audio Driver](https://github.com/VirtualDrivers/Virtual-Audio-Driver). It is C++, kept in its own `driver/` folder with its own licence. MS-PL code stays under MS-PL.
- **Rules:** installed only on request with the normal Windows admin prompt, never replaces another driver, and uninstalls cleanly.

**The obstacle is signing, not code.** Normal Windows PCs refuse kernel drivers that Microsoft has not signed. [Microsoft's program](https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/hardware-program-register) asks for an organization account, a legal contact and an EV certificate. The page does not describe registration for individuals, and certificate vendors say individuals cannot buy EV.

| Route | Needs | View |
|---|---|---|
| **Register a business** | Legal entity, paid yearly certificate | Cleanest long-term, and fully our brand |
| **Have an existing signer do it** | Agreement with an organization that already signs drivers, probably paid | Fastest if the price is acceptable |
| **Ask users to enable Windows test mode** | Turning off Secure Boot | **Rejected.** It weakens their PC, and some anti-cheat systems refuse to run that way |

Until it is signed, the button is hidden and the app explains what kind of device is needed without bundling or promoting a brand.

The driver is developed and crash-tested on a separate test PC or virtual machine, never on Liam's laptop. A kernel bug can crash Windows.

## 8. When things go wrong

| Event | Behaviour |
|---|---|
| Wi-Fi drops | Fade to silence, reconnect, resume |
| Another app or a phone call takes the mic | Phone detects the silenced recording and tells the PC, which shows why |
| PC sleeps | Phone returns to Waiting and the mic closes. PC redials on wake |
| Output device removed | Stop output, tell the user, wait for it |
| Versions do not match | Say which side needs updating |
| Samsung kills the service | PC shows the phone as lost. Phone explains the battery setting on next open |
| No microphone permission | Explain, and link to the system setting |

## 9. Structure

| Unit | Job | Depends on |
|---|---|---|
| `mic-core` | Packets, jitter buffer, drift, levels, statistics | Nothing platform-specific |
| `mic-codec` | Opus and PCM | libopus |
| `mic-dsp` | Effects chain | `nnnoiseless`, `sonora` (BSD-3, pure Rust, no unsafe C build) |
| `mic-link` | Handshake, pairing, sealed datagrams, replay check | `snow`, `blake2` |
| `mic-net` | Messages inside sealed datagrams: hello with settings, phone status | `mic-core`, `mic-codec` |
| `mic-win` | WASAPI output and loopback, device list, DPAPI, phone discovery | `wasapi`, `windows` |
| `mic-android` | AAudio capture, engine, pairing doorman, UniFFI surface | `mic-core`, `mic-codec`, `mic-net`, `mic-link` |
| `mic-pc` | The PC engine: key store, effect settings, receiver, finding phones, and the supervisor that connects, pairs and reconnects | All except `mic-android` (a test-only dependency) |
| `mic-cli` | Terminal front end on `mic-pc`; test sender, self-test, latency measurement | `mic-pc` and the crates under it |
| `apps/desktop` | Tray app. Rust: a controller that owns the engine, and the tray and panel window. React: the panel, which only shows state and sends choices; it sleeps while hidden | `mic-pc`, Tauri 2 |
| `apps/android` | Compose UI and foreground service. The screens (`ui/`) take plain state and callbacks; `MainActivity` builds that state from `MicService`. The status is read every 250 ms while the app is seen and every second while hidden, and the screen redraws only when the engine's change counter moves. The level dial redraws in the draw phase only. Motion: Settings > Animations (Off, Fast, Normal, Slow, default Normal), same easing as the desktop | `mic-android` |
| `driver` | Our virtual mic | Nothing above |

Only `mic-win`, `mic-pc` (through `mic-win`) and `mic-android` contain platform code, which keeps iOS possible.

## 10. Testing and targets

- **Automated:** packet parsing with random and hostile input, replay rejection, pairing with an attacker in the middle, jitter buffer against recorded delay patterns, drift over a simulated eight hours, effects checked for clipping and added delay.
- **On the A54 and Liam's PC:** screen off for one hour, overnight run, Wi-Fi drop, sleep and wake, incoming call, Discord and WhatsApp.
- **Gap:** there is no Windows 10 test machine yet. A virtual machine can check that it runs, but not its real delay.

| Measure | Target |
|---|---|
| Delay, phone mic to Windows output, Normal preset, effects off | 60 ms or less on good Wi-Fi |
| Same, Low latency preset | 50 ms or less |
| Delay change over eight hours | Under 5 ms |
| PC processor use while streaming, window closed | Under 2% |

These are targets to test. If the A54 cannot reach them, we record the real numbers and decide together.

## 11. Order of work

| Milestone | Done when |
|---|---|
| M0 Tools | Empty apps build on this PC and automatically on GitHub |
| M1 PC audio path | A test stream plays into a virtual cable for one hour with steady delay |
| M2 Phone to PC | Liam's voice reaches Discord over Wi-Fi, with measured delay. Done 2026-12-17 |
| M4 Sound | Noise suppression, EQ and the other effects. Built first, at Liam's request |
| M3 Secure link | Pairing, encryption, discovery, reconnect |
| M5 Interfaces | Liam approves a visual prototype, then both apps are built to match |
| M6 Virtual mic | Our driver works on the test machine, and a signing route is agreed |
| M7 First public release | Long tests, installer, APK, docs, Play closed test |
| M8 USB, M9 Bluetooth | After release |

M7 does not wait for M6: the app works with any virtual cable, and the install button appears when a signed driver exists. M2's unencrypted code-and-lock link was replaced by `mic-link` on 2026-12-17 (pairing and encryption). Discovery followed the same day.

## 12. Still open

- App name and app ID. The ID is needed before the first Play upload and the driver's public name.
- Signing route for the driver, needed by M6.
- Project folder, needed before M0.
