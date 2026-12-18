# Mic it

Turns an Android phone into a microphone for a Windows PC, over Wi-Fi. Free, open source, local only: no accounts, no cloud, no paywalls.

Work in progress, not ready for general use yet.

- Rust engine shared by phone and PC
- Opus audio, about 25-50 ms from voice to PC
- Paired and encrypted (Noise XX, six-digit code check)
- Echo cancellation, noise suppression, automatic level, EQ, all adjustable

Design: [docs/DESIGN.md](docs/DESIGN.md). Measurements: [docs/TESTING.md](docs/TESTING.md).

## Licence

MIT or Apache-2.0, at your choice.
