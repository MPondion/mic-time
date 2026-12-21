//! Finding phones running the app on this network, and deciding which to call.

use std::net::IpAddr;
use std::time::Duration;

use crate::{Result, store};

/// A phone that answered on the network.
#[derive(Clone, Debug, PartialEq)]
pub struct Nearby {
    /// The name it announces, like "Galaxy A54".
    pub name: String,
    pub addr: IpAddr,
    /// Where it answers, TCP and UDP alike.
    pub port: u16,
    /// Its key's short fingerprint, or "?" if it sent none.
    pub fingerprint: String,
    /// Already paired with this PC.
    pub paired: bool,
}

/// Which phone to call.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    One(Nearby),
    None,
    /// More than one would do; the person has to pick.
    Several(Vec<Nearby>),
    /// The phone to call announced an address outside this network.
    NotLocal(Nearby),
}

/// Looks for phones for `wait`, marking the ones paired with this PC.
pub fn search(wait: Duration) -> Result<Vec<Nearby>> {
    let service = format!("{}.local", mic_link::SERVICE);
    let found = mic_win::discover::browse(&service, wait)?;
    let paired: Vec<String> = store::phones()?
        .iter()
        .map(|p| mic_link::fingerprint(&p.key))
        .collect();
    Ok(found
        .iter()
        .map(|f| {
            let fingerprint = f.prop("id").unwrap_or("?").to_string();
            Nearby {
                paired: paired.contains(&fingerprint),
                name: f.name.clone(),
                addr: f.addr,
                port: f.port,
                fingerprint,
            }
        })
        .collect())
}

/// Whom to call, for a program that keeps trying.
#[derive(Clone, Debug, PartialEq)]
pub enum Group {
    None,
    /// Everything announcing itself as the same phone. All are worth a call:
    /// an announcement can be copied, and only the key says who is real.
    Same(Vec<Nearby>),
    /// One of each phone; the person has to pick.
    Several(Vec<Nearby>),
}

/// More copies than this are not called.
const COPIES: usize = 8;

/// `picked` is the fingerprint of the phone the person chose, if they did.
/// `prefer_paired` calls a paired phone when there is one.
pub fn group(
    found: &[Nearby],
    only_paired: bool,
    prefer_paired: bool,
    picked: Option<&str>,
) -> Group {
    let local = || found.iter().filter(|f| mic_net::is_local(f.addr));
    let paired = only_paired || (prefer_paired && local().any(|f| f.paired));
    let all: Vec<&Nearby> = local()
        .filter(|f| f.paired || !paired)
        .filter(|f| picked.is_none_or(|p| p == f.fingerprint))
        .collect();
    let mut each: Vec<Nearby> = Vec::new();
    for f in &all {
        if !each.iter().any(|e| e.fingerprint == f.fingerprint) {
            each.push((*f).clone());
        }
    }
    match each.len() {
        0 => Group::None,
        1 => Group::Same(all.into_iter().take(COPIES).cloned().collect()),
        _ => Group::Several(each),
    }
}

/// A paired phone if exactly one answered; otherwise, unless `only_paired`,
/// the only phone that answered. Only ever a phone on this network, as the
/// phone itself requires.
pub fn choose(found: &[Nearby], only_paired: bool) -> Choice {
    let mine: Vec<&Nearby> = found.iter().filter(|f| f.paired).collect();
    let pick = match (mine.as_slice(), found) {
        ([one], _) => *one,
        ([], [one]) if !only_paired => one,
        ([], _) if only_paired => return Choice::None,
        ([], []) => return Choice::None,
        ([], all) => return Choice::Several(all.to_vec()),
        (several, _) => return Choice::Several(several.iter().map(|&p| p.clone()).collect()),
    };
    if mic_net::is_local(pick.addr) {
        Choice::One(pick.clone())
    } else {
        Choice::NotLocal(pick.clone())
    }
}
