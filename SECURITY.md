# Security

Mic Time handles a live microphone, often on Wi-Fi you share with others. This page says what it protects against and what it does not.

It was written and attacked with the help of AI, and reviewed by a second AI that had not written it. **No security firm has audited it.**

## What it protects

- **Listening in.** All sound and control messages are encrypted (Noise XX: X25519, ChaCha20-Poly1305, BLAKE2). Each connection gets new keys.
- **Strangers connecting.** The phone refuses any PC it has not been paired with, unless you opened pairing yourself. Pairing closes after two minutes or three rejected codes.
- **Someone in the middle.** While pairing, both screens show six digits made from both devices' keys. An attacker between them causes different digits, and has one try in a million per attempt. This only works if you **compare the digits**.
- **Devices posing as your phone.** Names and announcements on the network are never trusted. The PC plays sound only from a phone whose key it saved when you paired.
- **Changed or replayed packets.** They are rejected.
- **Junk traffic.** Malformed messages are ignored, unfinished connections are cut off after a few seconds, and their number is limited.

The microphone opens only while a paired PC is connected, and Android shows its microphone indicator. Keys are protected by Android Keystore on the phone and by your Windows account on the PC.

## What it does not protect

- **Being seen.** While the phone app runs, it announces itself on the local network under the phone's name, with a fingerprint of its key. Others on that network can see that you use Mic Time, and when sound flows, though not what it says.
- **Being blocked.** Someone on the same Wi-Fi can disturb or stop the connection, for example by jamming it or copying the announcement. That can interrupt you, not let them listen.
- **A device already taken over.** Malware on the PC or phone can record the microphone directly.
- **Other programs on your PC.** Any program there can record from the virtual cable, as from any microphone.

On public Wi-Fi: pair at home if you can, compare every digit, and press Stop on the phone when you finish.

## Reporting a problem

Please do not open a public issue for a security hole. Use **Security > Report a vulnerability** on this repository. Only the latest release gets fixes.

## Checks

Attack tests run with `cargo test --workspace`: a man in the middle, impostor phones, replays, random packets, connection floods and slow-drip connections. `cargo deny check advisories sources` and `npm audit` look for known holes in the libraries.
