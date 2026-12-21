# Testing

## Automated

Run `cargo test --workspace`. The network tests simulate the phone, the network and the sound card with virtual time.

| Covered | How |
|---|---|
| Clock drift | Eight simulated hours at +100 and -100 ppm: delay moves less than 5 ms, no gaps |
| Jitter, loss, repeats, freezes | Simulated networks |
| Sound card that asks unevenly | Copies behaviour seen in VB-CABLE |
| Hostile packets | 200,000 random packets, no crash |
| Phone engine, with a fake microphone | Over real TCP and UDP: mic stays closed until a paired PC connects (strangers and unsealed packets get nothing), pairing saves the PC, a saved PC reconnects without a code, three rejected codes close pairing, a second PC is turned away while the same PC may reconnect, closing the connection or forgetting the PC stops the audio, only one pairing runs at a time (a second PC asking during pairing is told the phone is busy, so one "it matches" can never pair two PCs; checked the test fails without this), a flood of 200 silent connections is turned away and a paired PC connects right after, closes 3 seconds after the PC goes, mute, failed mic, every quality |
| Secure link (`mic-link`) | Both sides learn each other's keys, same six digits on both sides, someone in the middle gets different digits (20 tries), a PC changing its number after seeing the phone's is caught, every flipped bit in a datagram is rejected, replays and packets older than 1,024 rejected while late ones within the window are accepted, packets cannot be reflected or moved to another session, tampered control messages fail, garbage and random datagrams never crash, other protocol versions are told to update. Checked that the tests fail when the replay check, the commitment check or the phone's paired-PC check is removed |
| Effects (`mic-dsp`) | High-pass, every EQ band, noise suppression strength and its exact delay, gate, limiter, automatic level, live changes, damaged input. Echo removal (also with speaker sound in bursts and 400 ms late), steady hiss, background learning, ignoring silence, automatic level ignoring a fan switching on. The whole chain takes about 0.15 ms per 10 ms frame |
| Presets and saved settings | Each preset is named, in range and different where intended; saved settings read back exactly, a damaged file falls back line by line; checked the round-trip test fails when one value is saved wrong. Live with the fake phone: preset and change kept for the next connect |
| Opus and uncompressed | Round trip at every quality and frame length, damaged data, concealment |
| PC engine (`mic-pc`) | Key store (garbled lines skipped, chosen output remembered), effect words, the receiver without a sound card (counts packets, mute is silent, real speakers refused), which phone to call (a paired one among strangers, several named not picked, public addresses never called). The supervisor against the real phone engine in-process: a paired phone goes live, pairing waits for an answer and saves the phone, an unanswered pairing gives up, a restarted phone is called again without pairing, a phone that forgot this PC stops with the reason (even when its pairing is open), a phone that moved is found again. Checked that the last two fail when reconnects may pair or the search is skipped |

## Measured on Liam's laptop, 2026-12-17

Windows 11, VB-CABLE, release build. Sender, receiver and recorder ran on the same PC, so **this excludes the phone and real Wi-Fi**. Each run lasted about 21 seconds.

| Run | Delay to recording app (middle) | Gaps |
|---|---|---|
| Cable alone, nothing of ours | 73 ms (68 in another run) | - |
| Low latency, 5 ms frames | 79 ms | - |
| Normal | 94 ms (82 in another run) | - |
| Normal, ordinary 10 ms Windows buffers | 137 ms | - |
| Stable, 5% loss, 15 ms jitter, frames repeated | 111 ms | - |
| Tone, balanced quality, 15 ms jitter, +100 ppm | - | 0 |
| Tone, uncompressed | - | 0 |

- **Most of the delay is the virtual cable and its recording side.** Results vary by about 10 ms between runs.
- Small Windows buffers save roughly 40 ms compared with ordinary ones.
- The gap counter was checked both ways: it found 52 of 58 gaps when packets were dropped on purpose, and 32 when the buffer fault below was put back.
- Filling one audio buffer took at most 0.14 ms.

### Fault found and fixed

With one buffer queued, VB-CABLE's habit of taking two at once lost slices of audio and slowly raised the delay. Two are now queued, and the delay logic allows for uneven requests.

### Unexplained

The cable's recording side changes the level by itself: a steady tone starts near 0.9 and settles near 0.38 when 0.5 is sent. It happens without our audio path, so it looks like automatic gain from Windows or Nahimic. Find out before tuning voice quality.

## Galaxy A54 over real Wi-Fi, 2026-12-17

Android 17, Normal preset, Balanced quality, screen on. First 40 seconds:

| Measure | Result |
|---|---|
| Microphone mode | Low latency, exclusive, 2 ms bursts |
| Delay inside the phone's microphone path, as Android reports it | 6.4-7.6 ms |
| Network round trip | 4.1-6.2 ms |
| Packets lost | 0 of about 3,970 |
| Output ran dry | once |
| Estimated delay, voice to PC | 36-48 ms |

The estimate adds up measured parts. It leaves out the Windows output and the virtual cable, which added about 70 ms by themselves in the earlier test. The whole path has not been measured with a real sound.

### Fault found and fixed: effects

- The high-pass filter never switched on when it started enabled. Found by the test.
- Huge values in damaged audio made the noise library panic, which would stop the audio. Input is now capped at 4 times full scale.
- RNNoise's voice detector called pink noise switching on a voice, so automatic level boosted it 8 dB. Speech now also has to swing in level like syllables.
- Start-up silence was learned as the room (-138 dB). Digital silence is now ignored.

### Secure link with the fake phone, 2026-12-17

On this PC, `mic-cli connect` against the fake phone: pairing with code confirmation, the phone saved, connecting again without a code, and the fake phone killed and restarted mid-call. The PC called again by itself and audio resumed without pairing, with 0 packets lost afterwards.

### Discovery, 2026-12-17

A test announces a device from this PC through Windows and finds it with the same search the PC tool uses: name, port, ID and a local address. With the fake phone running, `mic-cli find` listed it as not paired, then as paired after pairing, and `connect` with no address found it and called it. Windows always announces this PC's own network address, where the fake phone does not listen, so the last step (the call connecting) was not possible on one PC.

### Found in a security review, 2026-12-17

Two PCs pairing at the same moment could both have been paired by one "it matches": only timing kept it from happening in tests. Fixed by allowing one pairing at a time. Connections still in their handshake are now capped at 32, so a flood cannot use up the phone's threads; while a flood holds those places, a paired PC may have to wait up to 5 seconds.

## Galaxy A54, secure link, 2026-12-18

Android 17, app targeting API 37, on the home Wi-Fi. `mic-cli connect` with no address found the phone by its announcement and called it. Pairing showed the same code on both sides, and after confirming on both the link came up encrypted and streamed into VB-CABLE. Liam then listened with sound playing on his speakers, with default effects including echo removal: "sounds clean".

### Faults found

- Fixed: the PC accepted only the exact word `yes`, so "it matches" refused the pairing. It now reads yes/no in ordinary words and asks again when unclear (tested).
- Fixed: after "It matches" the phone kept showing the code with no sign it was waiting for the PC. It now says to confirm on the PC (engine test; the screen itself not yet seen during a real pairing).
- Fixed: an old error stayed on the phone's screen after pairing opened. Opening pairing or starting one clears it (engine test).
- Fixed: the PC kept waiting for an answer after the phone's 60 seconds ran out. Both now share one time limit, and the PC says pairing stopped (test).
- Not a fault: the PC called the phone "Connected Device" because that is the phone's own name in Android's settings.

After the fixed app was installed over the old one, the phone still listed MY-PC, and `connect` reconnected with no code, encrypted, keeping the effect changes made during the call.

## PC engine moved into `mic-pc`, 2026-12-18

`mic-cli` now runs on the shared library the desktop app will use. Checked live with the fake phone: pairing, a phone restart (prints the drop, then Live), a phone that forgot this PC, and an unreachable phone, all with the same wording as before. On the Galaxy A54 both the old and the new build found the phone without an address, connected without a code and went Live. The A54 run of the new build was cut short, so CPU was compared with the fake phone instead, each build twice for 170 s:

| Build | CPU, % of one core | Memory |
|---|---|---|
| Before (`main`) | 1.87, 1.98 | 16.9 MB |
| After | 2.05, 2.07 | 16.9 MB |

The budget is the old figure plus 0.5% of one core, and under 60 MB: within it. The old build on the A54 used 1.8% and 17 MB.

### Phone over budget (found, not fixed)

The phone app, unchanged by this work, measured on the A54 while streaming: about 33% of one core with the screen on and 40% with it off (budgets 10% and 5%), 6 to 30% janky frames (budget under 1%), memory 90 to 103 MB (budget 150 MB). This is for the phone restyle to fix; why screen off costs more is not known yet.

## Desktop app, 2026-12-18 to 2026-12-20

The real `mic-time.exe` on one Windows 11 PC (1920x1080 at 125%), with the fake phone. Not yet with a real phone or in a real call.

**Works:** first run, choosing an output, pairing with the code, live, mute, presets, Fine-tune, settings, forgetting a phone, opening and closing from the tray, staying open while a code shows, sleeping while hidden. 108 workspace tests and 31 panel tests pass. Every screen was also looked at on made-up data in light, dark, High Contrast colours and 150% text: nothing cut off.

**CPU and memory**, animations on Normal, each state twice for 170 s. CPU is a share of one core, the app and its WebView together; memory is the engine's working set plus the WebView's private memory:

| State | CPU % | Memory | Budget |
|---|---|---|---|
| `mic-cli`, live | 1.99, 2.36 | 17 MB | the baseline |
| App live, panel open | 3.97, 4.03 | 130, 132 MB | under 3% above baseline, 180 MB |
| App live, panel closed | 1.98, 2.21 | 49 MB | 0.5% above baseline |
| Looking for a phone, panel open | 1.85, 1.99 | 126, 123 MB | none set |
| Looking for a phone, panel closed | 0.16, 0.17 | 43, 46 MB | none set |

The engine process alone is 38 MB (budget 60). Within every budget.

**Motion:** opening and closing Fine-tune, the longest gap between frames was 17 ms. The start-up mark was filmed in the real window: the window is blank for about 0.1 s, and the panel is in place in under a second.

**Glitches:** 30-minute self-test through VB-CABLE while the app was live into another virtual device. The panel was open at all 351 checks. 179,992 packets, none lost or late, the output never ran dry, delay steady at 10 ms, 1 click (at 7 s). The same test without the app had 3 clicks. The cause of these clicks is not known; the peak was 0.94 against 0.5 sent, as in earlier runs.

### Faults found

- Fixed: if the phone was muted when pairing finished, the app stayed in pairing mode, and its next restart could call a phone it did not know (test). Nothing could pair without a person confirming the code.
- Fixed: a change while the panel was opening could be missed (1 of 4 tries before, none of 20 after).
- Fixed: the dial stayed lit when silence was announced once (test).
- Fixed: a waiting ring animated in CSS used about 10% of a core; it now moves in steps.

### With the Galaxy A54, 2026-12-20

Paired with the code and live over Wi-Fi: encrypted, delay shown as 87 ms, no samples dropped on the phone. Measured every 30 s for 5 minutes with the phone screen on and 5 with it off, the phone app open in front. Per-thread figures from `/proc` over adb, share of one core:

| | Phone total | App main thread | `mic-engine` | `AAudio` | PC engine | PC WebView |
|---|---|---|---|---|---|---|
| Screen on | 33 to 43% | 11 to 17% | 9 to 12% | 8 to 9% | 1.8 to 3.3% | 0 to 5.7% (panel open, then closed) |
| Screen off | 34 to 50% | 11 to 18% | 13 to 20% | 9 to 12% | 2.1 to 3.4% | about 0 |

The app's main thread does as much with the screen off as on, so it is not drawing: it is the status refresh every 150 ms. Shares rise with the screen off, most likely because the CPU runs slower then, so the same work takes a larger share. The installed app is the debug build. PC memory stayed at 36 to 37 MB.

Fault found and fixed: pressing Pair on the PC before Pair a PC on the phone made the PC stop for good. It now waits and says "On your phone, tap Pair a PC" (test).

Not done: a real Discord or WhatsApp call, and unplugging the output while live.

### Phone app, release build, 2026-12-20

After three fixes (the engine wakes once per 10 ms frame instead of per microphone burst; the screen redraws only when something changed, and the status is read every 250 ms while visible and every second while hidden; the level meter runs only while visible) and a release build (shrunk, 2.9 MB instead of 34 MB). Same method, share of one core:

| | Phone total | Main + drawing | `mic-engine` | `AAudio` | Budget |
|---|---|---|---|---|---|
| App open and drawing | 33 to 35% | 11 to 14% | 9 to 10% | 7% | under 10% |
| Not drawing (lock screen) | 15 to 18% | under 0.1% | 9 to 10% | 6 to 7% | under 5% |

The phone locked itself after about 1.5 minutes, so the drawing figures come from the first minute only. With the app hidden the main thread is idle (it was 11 to 18%), so the not-drawing figure was cut by about two thirds. What is left is the audio itself: `mic-engine` (encode, encrypt, send) and Android's `AAudio` microphone thread. Both are over budget on their own. Frames: 19 of 1,269 janky (1.5%, budget under 1%), 99th percentile 15 ms. Memory 39 MB PSS (budget 150 MB). PC engine 1.7 to 4.5%, 38 MB.

### Phone app, new look, 2026-12-20

Screen tests run on the PC with Robolectric (`gradle :app:testDebugUnitTest`): every state's words and main button, pairing surviving a rotation, missing permissions offering Open settings, every button at least 48 dp, animations off meaning instant, and the speed setting. `ShotsTest` renders the states to `apps/android/app/build/shots`, light and dark, at 390 x 844 dp, and at 320 x 640 dp with text at twice the size.

Fault found and fixed: at twice the text size on a small screen, "It matches" broke inside the word. Paired buttons now stack from 1.5 times the text size (test).

Not measured after the new look (paused by Liam): CPU, frames and memory on the A54. The audio floor found above (`mic-engine` plus `AAudio`, 15 to 18% of a core) is unchanged; Opus complexity can now be set (`Encoder::with_complexity`) but the phone still uses the default until it is measured.

On the A54 (debug build, made-up states): live, pairing, missing permissions and no PC yet, in dark and light, text at 1.3 and 2 times, and text at 2 times with the display size raised from 420 to 520. All laid out correctly: titles wrap, paired buttons stack at large text, the page scrolls when it is taller than the screen. Settings put back afterwards.

Not checked on a real phone yet: a screen recording of the opening; frame times without a video call running; other phones and Android versions.

### Phone app, new look measured, and the audio floor, 2026-12-20

Release build on the A54, live to the PC, during a WhatsApp video call on the same phone (its picture-in-picture window on screen, its own microphone and speaker in use), so every figure here carries that load. Share of one core, 30 s samples:

| | Phone total | `mic-engine` | `AAudio` | Drawing (main + RenderThread) | Budget |
|---|---|---|---|---|---|
| App open and drawing | 42 to 48% | 11 to 13% | 6 to 7% | 18 to 20% | under 10% |
| App hidden, screen on | 19 to 22% | 12 to 14% | 7% | 0 | under 5% |
| Screen off | 22 to 24% | 14 to 16% | 7.5 to 8% | 0 | under 5% |

Frames over the opening and 10 mute changes: 61 of 688 janky (8.9%); while open for 3 minutes: 1,238 of 3,535 janky (35%), 99th percentile 20 ms. Budget under 1%. Without the call, the old screen had 1.5%; the video call's window is drawn over ours, so this is not yet a fair reading of the new screen. Memory 72 MB PSS (budget 150 MB). PC engine 1.4 to 3%.

Process killed while waiting with the screen off (Review Focus 5): reopening shows Off with Start and the paired PC; no service left running. `am kill` cannot end a process with a foreground service, so it was ended with `am crash`.

Audio floor, each change alone, app hidden:

| Change | Phone total | `mic-engine` | `AAudio` | Phone mic delay | Voice to PC |
|---|---|---|---|---|---|
| Now (Opus complexity 10, low-latency exclusive capture, 2 ms bursts) | 20% | 13% | 7% | 7 ms | 54 to 63 ms |
| Opus complexity 5 | 17 to 19% (first minute, then the app was brought forward) | 9 to 11.5% | 6 to 7% | not measured | not measured |
| AAudio callback every 10 ms instead of every burst | 20% | 13% | 7% | 8 ms | 62 ms |
| AAudio normal capture (no low-latency path) | 5 to 10% | 4 to 9% | not shown as a thread | 11 to 36 ms | 98 to 108 ms, in bursts (11 dry-outs, 28 skips in 45 s) |

Only normal capture gets near the budget, at about 45 ms more delay and uneven arrival. Complexity 5 saves 2 to 3 points with the same packet size (tests: decodes, size within 10%). Neither is adopted yet: both are Liam's call (delay against battery, and sound quality).

Liam chose complexity 5 and kept the low-latency capture (2026-12-20). Release build, app hidden, same call running: 17% of a core (`mic-engine` 10%, `AAudio` 6.5%), phone mic 8 ms, voice to PC 50 to 55 ms, nothing lost. Within the new budget of 20% (Liam, 2026-12-20; it was 5%). In one of two runs the phone's service stopped after about 10 seconds with nothing in the crash log; the second run held for the full 3 minutes. Watch for it.

### Lag spikes, 2026-12-21

After 5 to 8 hours of gaming and calls, one complaint: now and then the voice came a second or two late, then recovered. That session kept no record, so the cause was found by simulating Wi-Fi stalls (`crates/mic-core/tests/spikes.rs`). After a stall of 600 ms whose backlog drains slowly:

| Time after the stall | Voice late, before | Voice late, after the fix |
|---|---|---|
| 1 s | 630 ms | at most 110 ms once the network has caught up |
| 2 s | 340 ms | same |
| 4 s | 140 ms | same |

So Wi-Fi stalls start it and the app was slow to recover. Not confirmed yet in a real session. The PC now also reads packets at audio priority, the phone marks its packets as voice, and Settings > Sound breaks (and `connection.log` in the settings folder) says whether a break came from the network or a busy PC.

### Security round, 2026-12-21

- **Hole found and fixed:** a device copying the paired phone's announcement could answer as the phone and be played without any code. The PC now accepts only keys it saved. Both attack tests failed before the fix.
- **An independent review** (a second AI model instance that had not written the code, not a security firm) found no way to listen in or to pair without a person's yes. It found these, now fixed, each with a test unless noted:
  - A PC that lost power kept every other PC out until Stop was pressed on the phone.
  - A stranger could hold up pairing for over an hour by sending one byte at a time.
  - Disconnect could hang for over a minute behind a silent device, and a garbled answer stopped the PC program until Try again.
  - Copies of the phone's announcement hid the real phone. All copies are now called, and only the right key gets in. With several phones nearby the person picks one.
  - "It matches" could count for a code that had just replaced the one compared. It now names the code.
  - After granting a refused permission in Android's settings, the phone app stayed on the permission screen (no test).
  - Speakers held by another program kept the sound from starting; it now runs without echo removal (no test). A passing read error could reset the keys (no test).
- Found and left for later: echo removal does not follow a change of the default speakers until the phone reconnects. Stop then Start on the phone within 10 seconds counts as a break from the network.
- Names from the other side lose hidden and direction-changing characters. The handshake has one deadline of a few seconds (a byte now and then used to keep a place). Taps through another app's window on the phone are ignored.
- `cargo deny check advisories sources` and `npm audit`: nothing known. No keys or passwords in the git history.
- Known and accepted: someone on the same Wi-Fi can block or disturb the connection.

### Desktop refinements, 2026-12-21

Disconnect, window modes, tray actions and hotkeys: covered by tests with a made-up engine, and the release program was opened once with an empty settings folder. Pressing a hotkey inside a full-screen game, and the tray actions by hand, are not tested yet.

### Desktop app, not tested yet

- A real Discord or WhatsApp call
- The output device unplugged while live
- Windows 10; real display scaling other than 125%; more than one monitor; Windows' own High Contrast themes
- Starting with Windows, after a real restart

## Not tested yet

- Reconnecting after the phone itself restarts (only an app update, and the fake phone restarting, were tested)
- The output device disappearing mid-call (should stop with "output stopped"; needs a device unplugged)
- The Android 17 local-network permission prompt, and what happens when it is refused

- Echo cancellation, steady-noise removal and background learning over a long call, and in a call where the other person reports what they hear
- Echo cancellation when the speaker and phone clocks drift apart for a long time

- Screen off, Wi-Fi dropouts, encryption (not written), sleep and wake, unplugging devices
- Windows 10, VoiceMeeter
- Discord and WhatsApp
- A clean one-hour run on an idle PC. The second attempt (2026-12-17) ran the full hour through VB-CABLE with a steady tone: 360,000 packets, none lost, late or skipped, and the delay always came back to 10 ms. But the output ran dry 5 times and the tone had 10 clicks, at times when I was building the app and the phone app on the same PC. The peak level was also 1.13 against 0.5 sent, so something else may have played into the cable. The third attempt (2026-12-18, PC idle overnight, echo removal off): 360,000 packets, none lost or late, the output never ran dry and the delay held at 10 ms. But at 15 minutes one event cost about 0.6 s: 60 packets skipped to catch up and a burst of clicks, with a peak of 2.73 against 0.5 sent, so the cable briefly carried something loud or stalled. 51 clicks in all, the rest isolated. Not explained yet; candidates are Windows power saving (the screen turns off after 10 minutes without input) or another app using the cable. Next: log the time of each skip and click, and repeat with the screen kept on

## Beta 0.1, 2026-12-21

The signed phone app and the release build of the Windows program were paired and used in a short real call on the Galaxy A54 and the Windows 11 PC: reported as working well. The only recorded break was a deliberate Stop and Start on the phone. The fix for growing delay has not been confirmed in a session of several hours.

## 0.1.1, 2026-12-21

- New app icons. The phone's reply was lost when the person tapped "doesn't match" after the PC had already said yes: the PC saw a dropped connection. Reproduced in a test, then fixed. Nothing was ever paired by it.
- All suites pass while running at the same time, three times in a row.
