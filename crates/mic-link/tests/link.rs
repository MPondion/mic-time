//! The secure link, attacked from every side we could think of.

use std::net::{TcpListener, TcpStream};
use std::thread;

use mic_link::*;

fn intro(name: &str, session: u32) -> Intro {
    Intro {
        version: VERSION,
        name: name.into(),
        session,
    }
}

/// A connected pair of real TCP sockets.
fn sockets() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let pc = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (phone, _) = listener.accept().unwrap();
    (pc, phone)
}

/// Handshake between a PC and a phone. Returns both sessions and streams.
fn link(pc_id: &Identity, phone_id: &Identity) -> ((Session, TcpStream), (Session, TcpStream)) {
    let (mut pc, mut phone) = sockets();
    let phone_id = phone_id.clone();
    let phone_side = thread::spawn(move || {
        let s = accept(&mut phone, &phone_id, &intro("Galaxy", 0xABCD_1234)).unwrap();
        (s, phone)
    });
    let s = connect(&mut pc, pc_id, &intro("Liam's PC", 99)).unwrap();
    ((s, pc), phone_side.join().unwrap())
}

#[test]
fn both_sides_learn_who_the_other_is() {
    let (pc_id, phone_id) = (Identity::generate(), Identity::generate());
    let ((pc, _), (phone, _)) = link(&pc_id, &phone_id);
    assert_eq!(pc.peer_key, phone_id.public);
    assert_eq!(phone.peer_key, pc_id.public);
    assert_eq!(pc.peer.name, "Galaxy");
    assert_eq!(phone.peer.name, "Liam's PC");
    // The phone chooses the session; the PC's own number is ignored.
    assert_eq!((pc.session, phone.session), (0xABCD_1234, 0xABCD_1234));
}

#[test]
fn identities_survive_being_saved() {
    let id = Identity::generate();
    let back = Identity::from_bytes(&id.to_bytes());
    let ((pc, _), _) = link(&Identity::generate(), &back);
    assert_eq!(pc.peer_key, id.public);
    // Debug output never shows the private key.
    assert!(!format!("{id:?}").contains(&format!("{:?}", &id.to_bytes()[..4])));
}

#[test]
fn pairing_gives_both_people_the_same_six_digits() {
    let ((mut pc, mut pc_tcp), (mut phone, mut phone_tcp)) =
        link(&Identity::generate(), &Identity::generate());
    let phone_side = thread::spawn(move || pair_as_phone(&mut phone, &mut phone_tcp).unwrap());
    let a = pair_as_pc(&mut pc, &mut pc_tcp).unwrap();
    let b = phone_side.join().unwrap();
    assert_eq!(a, b);
    assert!(a < 1_000_000);
    assert_eq!(show_code(4_007), "004 007");
}

#[test]
fn someone_in_the_middle_gets_different_codes_on_each_side() {
    // The attacker answers the PC as a phone and calls the phone as a PC,
    // relaying everything. Each leg has its own handshake, so its own code.
    let (pc_id, phone_id, mallory) = (
        Identity::generate(),
        Identity::generate(),
        Identity::generate(),
    );
    let mut same = 0;
    for _ in 0..20 {
        let ((mut pc, mut pc_tcp), (mut fake_phone, mut fake_phone_tcp)) = link(&pc_id, &mallory);
        let ((mut fake_pc, mut fake_pc_tcp), (mut phone, mut phone_tcp)) =
            link(&mallory, &phone_id);
        let a = thread::spawn(move || pair_as_phone(&mut fake_phone, &mut fake_phone_tcp).unwrap());
        let b = thread::spawn(move || pair_as_phone(&mut phone, &mut phone_tcp).unwrap());
        let on_pc = pair_as_pc(&mut pc, &mut pc_tcp).unwrap();
        let _ = pair_as_pc(&mut fake_pc, &mut fake_pc_tcp).unwrap();
        let _ = a.join().unwrap();
        let on_phone = b.join().unwrap();
        same += (on_pc == on_phone) as u32;
    }
    // One chance in a million each time.
    assert_eq!(same, 0);
}

#[test]
fn a_pc_that_changes_its_number_after_seeing_the_phones_is_caught() {
    let ((mut pc, mut pc_tcp), (mut phone, mut phone_tcp)) =
        link(&Identity::generate(), &Identity::generate());
    let phone_side = thread::spawn(move || pair_as_phone(&mut phone, &mut phone_tcp));
    pc.send_control(&mut pc_tcp, Control::Commit([7; 32]))
        .unwrap();
    assert!(matches!(
        pc.recv_control(&mut pc_tcp).unwrap(),
        Control::Nonce(_)
    ));
    pc.send_control(&mut pc_tcp, Control::Reveal([8; 32]))
        .unwrap();
    assert!(matches!(phone_side.join().unwrap(), Err(Error::Mismatch)));
}

#[test]
fn control_messages_arrive_and_refusals_are_explained() {
    let ((mut pc, mut pc_tcp), (mut phone, mut phone_tcp)) =
        link(&Identity::generate(), &Identity::generate());
    pc.send_control(&mut pc_tcp, Control::Hello { knows_you: true })
        .unwrap();
    assert_eq!(
        phone.recv_control(&mut phone_tcp).unwrap(),
        Control::Hello { knows_you: true }
    );
    phone
        .send_control(&mut phone_tcp, Control::Refuse(Refusal::NotPaired))
        .unwrap();
    let got = pc.recv_control(&mut pc_tcp).unwrap();
    assert_eq!(got, Control::Refuse(Refusal::NotPaired));
    let phone_side = thread::spawn(move || {
        phone
            .send_control(&mut phone_tcp, Control::Refuse(Refusal::Busy))
            .unwrap();
    });
    assert!(matches!(
        pair_as_pc(&mut pc, &mut pc_tcp),
        Err(Error::Refused(Refusal::Busy))
    ));
    phone_side.join().unwrap();
}

#[test]
fn audio_round_trips_in_both_directions() {
    let ((mut pc, _), (mut phone, _)) = link(&Identity::generate(), &Identity::generate());
    let mut wire = [0; MAX_DATAGRAM];
    let mut out = [0; MAX_DATAGRAM];
    let audio = [42u8; MAX_INNER];
    let n = phone.seal(&audio, &mut wire).unwrap();
    assert_eq!(n, MAX_DATAGRAM);
    assert_eq!(pc.open(&wire[..n], &mut out).unwrap(), &audio[..]);
    let n = pc.seal(b"probe", &mut wire).unwrap();
    assert_eq!(phone.open(&wire[..n], &mut out).unwrap(), b"probe");
    // Too big to fit one datagram.
    assert!(phone.seal(&[0; MAX_INNER + 1], &mut wire).is_err());
}

#[test]
fn any_changed_byte_is_rejected() {
    let ((mut pc, _), (mut phone, _)) = link(&Identity::generate(), &Identity::generate());
    let mut wire = [0; MAX_DATAGRAM];
    let mut out = [0; MAX_DATAGRAM];
    let n = phone.seal(b"hello from the phone", &mut wire).unwrap();
    for at in 0..n {
        for bit in [1u8, 0x80] {
            let mut bad = wire;
            bad[at] ^= bit;
            assert!(
                pc.open(&bad[..n], &mut out).is_none(),
                "byte {at} bit {bit}"
            );
        }
    }
    // Truncated or padded.
    assert!(pc.open(&wire[..n - 1], &mut out).is_none());
    let mut long = wire;
    long[n] = 0;
    assert!(pc.open(&long[..n + 1], &mut out).is_none());
    // The real one still works after all that.
    assert!(pc.open(&wire[..n], &mut out).is_some());
}

#[test]
fn replayed_and_ancient_packets_are_rejected_but_late_ones_are_fine() {
    let ((mut pc, _), (mut phone, _)) = link(&Identity::generate(), &Identity::generate());
    let mut out = [0; MAX_DATAGRAM];
    let packets: Vec<Vec<u8>> = (0..1_100u32)
        .map(|i| {
            let mut w = [0; MAX_DATAGRAM];
            let n = phone.seal(&i.to_le_bytes(), &mut w).unwrap();
            w[..n].to_vec()
        })
        .collect();
    assert!(pc.open(&packets[5], &mut out).is_some());
    assert!(pc.open(&packets[5], &mut out).is_none(), "replay accepted");
    // Out of order within the window: accepted once.
    assert!(pc.open(&packets[3], &mut out).is_some());
    assert!(pc.open(&packets[3], &mut out).is_none());
    assert!(pc.open(&packets[1_099], &mut out).is_some());
    // 1,099 - 4 is beyond the 1,024 window.
    assert!(pc.open(&packets[4], &mut out).is_none(), "ancient accepted");
    assert!(pc.open(&packets[1_000], &mut out).is_some());
}

#[test]
fn packets_cannot_be_reflected_or_moved_between_sessions() {
    let (pc_id, phone_id) = (Identity::generate(), Identity::generate());
    let ((mut pc, _), (mut phone, _)) = link(&pc_id, &phone_id);
    let ((mut pc2, _), _) = link(&pc_id, &phone_id);
    let mut wire = [0; MAX_DATAGRAM];
    let mut out = [0; MAX_DATAGRAM];
    let n = pc.seal(b"probe", &mut wire).unwrap();
    // Sent back to the PC itself: the directions use different keys.
    assert!(pc.open(&wire[..n], &mut out).is_none());
    let n = phone.seal(b"audio", &mut wire).unwrap();
    // Same devices, a later connection: different keys and session.
    assert!(pc2.open(&wire[..n], &mut out).is_none());
    assert_eq!(session_of(&wire[..n]), Some(0xABCD_1234));
}

#[test]
fn a_tampered_control_message_ends_the_conversation() {
    let ((mut pc, _), (mut phone, _)) = link(&Identity::generate(), &Identity::generate());
    let mut wire = Vec::new();
    pc.send_control(&mut wire, Control::Welcome).unwrap();
    let last = wire.len() - 1;
    wire[last] ^= 1;
    assert!(phone.recv_control(&mut wire.as_slice()).is_err());
}

#[test]
fn strangers_and_garbage_never_crash_the_phone() {
    let phone_id = Identity::generate();
    let samples: [&[u8]; 5] = [
        b"",
        &[0xFF, 0xFF],
        &[3, 0, 1, 2, 3],
        b"\x20\x00GET / HTTP/1.1\r\nHost: x\r\n\r\n",
        &[0x30, 0x00],
    ];
    for bytes in samples {
        let mut stream = std::io::Cursor::new(bytes.to_vec());
        assert!(accept(&mut stream, &phone_id, &intro("Galaxy", 1)).is_err());
    }
    // Random datagrams.
    let ((mut pc, _), _) = link(&Identity::generate(), &phone_id);
    let mut out = [0; MAX_DATAGRAM];
    let mut x = 7u32;
    for len in 0..1_300 {
        let junk: Vec<u8> = (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        assert!(pc.open(&junk, &mut out).is_none());
    }
}

#[test]
fn an_app_with_another_protocol_version_is_told_to_update() {
    let (mut pc, mut phone) = sockets();
    let phone_id = Identity::generate();
    let phone_side = thread::spawn(move || {
        let mut old = intro("Old phone", 1);
        old.version = VERSION + 1;
        accept(&mut phone, &phone_id, &old).map(|_| ())
    });
    let got = connect(&mut pc, &Identity::generate(), &intro("PC", 0));
    assert!(matches!(got, Err(Error::Version(v)) if v == VERSION + 1));
    drop(pc);
    assert!(phone_side.join().unwrap().is_err());
}

#[test]
fn long_names_are_cut_safely() {
    let (mut pc, mut phone) = sockets();
    let phone_id = Identity::generate();
    let phone_side = thread::spawn(move || {
        accept(&mut phone, &phone_id, &intro("é".repeat(100).as_str(), 1)).unwrap()
    });
    let s = connect(&mut pc, &Identity::generate(), &intro("PC", 0)).unwrap();
    phone_side.join().unwrap();
    assert!(s.peer.name.len() <= MAX_NAME);
    assert!(s.peer.name.chars().all(|c| c == 'é'));
    assert_eq!(fingerprint(&[0; 32]).len(), 11);
}

/// On shared Wi-Fi anyone can announce themselves as your phone. Saying
/// "welcome" without pairing must not get them in.
#[test]
fn a_stranger_cannot_skip_pairing_by_saying_welcome() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    let stranger = thread::spawn(move || {
        let (mut tcp, _) = listener.accept().unwrap();
        let mut s = accept(&mut tcp, &Identity::generate(), &intro("Galaxy", 5)).unwrap();
        assert_eq!(
            s.recv_control(&mut tcp).unwrap(),
            Control::Hello { knows_you: false }
        );
        s.send_control(&mut tcp, Control::Welcome).unwrap();
    });
    let r = dial(at, &Identity::generate(), "PC", |_| false, |_, _| true);
    stranger.join().unwrap();
    assert!(matches!(r, Err(Error::Stranger)), "let in: {}", r.is_ok());
}

#[test]
fn names_cannot_hide_or_reverse_characters() {
    for (sent, shown) in [
        ("Liam's PC", "Liam's PC"),
        ("PC\u{202e}live\u{200b}\r\n\t", "PClive"),
        ("\u{200b} ", "Unnamed device"),
        ("Büro-PC 日本", "Büro-PC 日本"),
    ] {
        let (mut pc, mut phone) = sockets();
        let side = thread::spawn(move || {
            accept(&mut phone, &Identity::generate(), &intro("Phone", 1))
                .unwrap()
                .peer
                .name
        });
        connect(&mut pc, &Identity::generate(), &intro(sent, 0)).unwrap();
        assert_eq!(side.join().unwrap(), shown);
    }
}
