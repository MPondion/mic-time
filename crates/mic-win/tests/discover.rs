//! Announces a fake phone from this PC and finds it with the same search the
//! PC tool uses for real phones.

use std::time::Duration;

use mic_win::discover::{advertise, browse};

#[test]
fn an_announced_device_is_found_with_its_address_port_and_id() {
    let service = "_micittest._tcp.local";
    let _advert = advertise(
        &format!("Test phone.{service}"),
        47_999,
        &[("id", "AB-CD-EF-01"), ("v", "1")],
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let found = browse(service, Duration::from_secs(3)).unwrap();
    let phone = found
        .iter()
        .find(|f| f.name == "Test phone")
        .unwrap_or_else(|| panic!("not found among {found:?}"));
    assert_eq!(phone.port, 47_999);
    assert_eq!(phone.prop("id"), Some("AB-CD-EF-01"));
    // Windows announces this PC's own network address.
    assert!(
        phone.addr.is_ipv4() && mic_net::is_local(phone.addr),
        "{}",
        phone.addr
    );
}

#[test]
fn searching_for_something_absent_finds_nothing_quickly() {
    let found = browse("_nothinghere._tcp.local", Duration::from_millis(800)).unwrap();
    assert!(found.is_empty());
}
