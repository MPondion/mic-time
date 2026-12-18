use std::net::IpAddr;

use mic_pc::discover::{Choice, Nearby, choose};

fn phone(name: &str, addr: &str, paired: bool) -> Nearby {
    Nearby {
        name: name.into(),
        addr: addr.parse::<IpAddr>().unwrap(),
        port: mic_link::PORT,
        fingerprint: format!("{name}-id"),
        paired,
    }
}

fn names(c: &Choice) -> Vec<String> {
    match c {
        Choice::One(p) | Choice::NotLocal(p) => vec![p.name.clone()],
        Choice::Several(all) => all.iter().map(|p| p.name.clone()).collect(),
        Choice::None => vec![],
    }
}

#[test]
fn the_paired_phone_is_chosen_among_strangers() {
    let found = [
        phone("Pixel", "192.168.1.20", false),
        phone("Galaxy", "192.168.1.21", true),
    ];
    let c = choose(&found, false);
    assert!(matches!(c, Choice::One(_)));
    assert_eq!(names(&c), ["Galaxy"]);
}

#[test]
fn a_lone_unpaired_phone_is_chosen_only_when_pairing_is_allowed() {
    let found = [phone("Pixel", "192.168.1.20", false)];
    assert!(matches!(choose(&found, false), Choice::One(_)));
    assert!(matches!(choose(&found, true), Choice::None));
    assert!(matches!(choose(&[], false), Choice::None));
}

#[test]
fn several_candidates_are_all_named() {
    let paired = [
        phone("Galaxy", "192.168.1.21", true),
        phone("Tablet", "192.168.1.22", true),
        phone("Pixel", "192.168.1.20", false),
    ];
    let c = choose(&paired, false);
    assert!(matches!(c, Choice::Several(_)));
    assert_eq!(names(&c), ["Galaxy", "Tablet"]);

    let strangers = [
        phone("Pixel", "192.168.1.20", false),
        phone("Moto", "192.168.1.23", false),
    ];
    assert_eq!(names(&choose(&strangers, false)), ["Pixel", "Moto"]);
    assert!(matches!(choose(&strangers, true), Choice::None));
}

#[test]
fn a_phone_announcing_a_public_address_is_not_called() {
    let found = [phone("Galaxy", "8.8.8.8", true)];
    assert!(matches!(choose(&found, false), Choice::NotLocal(_)));
}
