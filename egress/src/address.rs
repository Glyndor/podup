//! The addresses the proxy does not connect to unless a rule says the destination is private: a name that is allowed can still resolve to the machine itself or to a private network.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Why an address is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
	/// The address stands for no host at all.
	Unspecified,
	/// The address is the machine the proxy runs on.
	Loopback,
	/// The address is on a private network.
	Private,
	/// The address is in the range carriers use for the networks of their own customers.
	Shared,
	/// The address is on the link and is not reachable off it.
	LinkLocal,
	/// The address reaches a group of machines at once.
	Multicast,
	/// The address is kept for a use the proxy does not serve.
	Reserved,
	/// The address carries another address inside it, which the network translates.
	Translated,
	/// The address is where a cloud serves the credentials and settings of the machine.
	Metadata,
}

impl Refused {
	/// The word a log line carries for this reason.
	pub fn as_str(self) -> &'static str {
		match self {
			Refused::Unspecified => "unspecified",
			Refused::Loopback => "loopback",
			Refused::Private => "private",
			Refused::Shared => "shared",
			Refused::LinkLocal => "link_local",
			Refused::Multicast => "multicast",
			Refused::Reserved => "reserved",
			Refused::Translated => "translated",
			Refused::Metadata => "metadata",
		}
	}
}

/// The reason the proxy refuses `address`, or `None` when it may connect to it.
pub fn refusal(address: IpAddr) -> Option<Refused> {
	match address {
		IpAddr::V4(v4) => refusal_v4(v4),
		IpAddr::V6(v6) => refusal_v6(v6),
	}
}

/// The cloud metadata addresses that sit in a private, shared or public range, where the range
/// alone would let a private destination reach them or would not refuse them at all. The ones on
/// the link are refused with it.
const METADATA_V4: [Ipv4Addr; 2] = [
	Ipv4Addr::new(100, 100, 100, 200),
	Ipv4Addr::new(168, 63, 129, 16),
];

/// The cloud metadata addresses of their own in IPv6, which sit in the unique local range.
const METADATA_V6: [Ipv6Addr; 3] = [
	Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254),
	Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0023),
	Ipv6Addr::new(0xfd20, 0x00ce, 0, 0, 0, 0, 0, 0x0254),
];

/// The most addresses kept for one destination.
pub const MAX_ADDRESSES: usize = 16;

/// Why the addresses a name resolved to are not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denied {
	/// The name resolved to no address.
	Empty,
	/// One of the addresses is refused, for this reason.
	Address(Refused),
}

/// Decides over every address a name resolved to, and gives back the ones the proxy may connect to.
///
/// One refused address refuses the whole name, because a name that mixes a public and a private
/// address is how a lookup is turned against the proxy. The caller connects only to the
/// addresses returned here, with no second lookup.
///
/// A private destination lifts the refusal of private and shared addresses only. Every other
/// reason still refuses the whole name.
pub fn admit(resolved: &[IpAddr], private: bool) -> Result<Vec<IpAddr>, Denied> {
	if resolved.is_empty() {
		return Err(Denied::Empty);
	}
	let mut judged: Vec<IpAddr> = Vec::with_capacity(resolved.len());
	let mut refused: Option<Refused> = None;
	for address in resolved {
		let address = unmap(*address);
		if let Some(reason) = refusal(address) {
			if refused.is_none() && !(private && lifted_for_private(reason)) {
				refused = Some(reason);
			}
		}
		judged.push(address);
	}
	if let Some(reason) = refused {
		return Err(Denied::Address(reason));
	}
	let mut kept: Vec<IpAddr> = Vec::with_capacity(MAX_ADDRESSES);
	for address in judged {
		if kept.contains(&address) {
			continue;
		}
		if kept.len() == MAX_ADDRESSES {
			continue;
		}
		kept.push(address);
	}
	Ok(kept)
}

/// The reason the proxy refuses an IPv4 address.
fn refusal_v4(address: Ipv4Addr) -> Option<Refused> {
	if METADATA_V4.contains(&address) {
		return Some(Refused::Metadata);
	}
	let octets = address.octets();
	match octets[0] {
		0 => Some(Refused::Unspecified),
		10 => Some(Refused::Private),
		100 => match octets[1] {
			64..=127 => Some(Refused::Shared),
			_ => None,
		},
		127 => Some(Refused::Loopback),
		169 => match octets[1] {
			254 => Some(Refused::LinkLocal),
			_ => None,
		},
		172 => match octets[1] {
			16..=31 => Some(Refused::Private),
			_ => None,
		},
		192 => match (octets[1], octets[2]) {
			(168, _) => Some(Refused::Private),
			(0, 0) => Some(Refused::Reserved),
			_ => None,
		},
		198 => match octets[1] {
			18 | 19 => Some(Refused::Reserved),
			_ => None,
		},
		224..=239 => Some(Refused::Multicast),
		240..=255 => Some(Refused::Reserved),
		_ => None,
	}
}

/// The reason the proxy refuses an IPv6 address.
fn refusal_v6(address: Ipv6Addr) -> Option<Refused> {
	let segments = address.segments();
	let octets = address.octets();
	if address.is_unspecified() {
		return Some(Refused::Unspecified);
	}
	if address.is_loopback() {
		return Some(Refused::Loopback);
	}
	if METADATA_V6.contains(&address) {
		return Some(Refused::Metadata);
	}
	if zero_head(&segments, 5) && segments[5] == 0xffff {
		return refusal_v4(embedded_v4(&octets, 12));
	}
	// The IPv4-translated form, `::ffff:0:a.b.c.d`, is judged by the IPv4 address it carries.
	if zero_head(&segments, 4) && segments[4] == 0xffff && segments[5] == 0 {
		return refusal_v4(embedded_v4(&octets, 12));
	}
	if zero_head(&segments, 6) {
		return Some(Refused::Reserved);
	}
	if segments[0] == 0x0064 && segments[1] == 0xff9b && zero_head(&segments[2..], 4) {
		return refusal_v4(embedded_v4(&octets, 12));
	}
	if segments[0] == 0x0064 && segments[1] == 0xff9b && segments[2] == 0x0001 {
		return Some(Refused::Translated);
	}
	if segments[0] == 0x2002 {
		return refusal_v4(embedded_v4(&octets, 2));
	}
	if segments[0] == 0x2001 && segments[1] == 0 {
		return Some(Refused::Reserved);
	}
	if segments[0] & 0xfe00 == 0xfc00 {
		return Some(Refused::Private);
	}
	if segments[0] & 0xffc0 == 0xfec0 {
		return Some(Refused::Private);
	}
	if segments[0] & 0xffc0 == 0xfe80 {
		return Some(Refused::LinkLocal);
	}
	if segments[0] & 0xff00 == 0xff00 {
		return Some(Refused::Multicast);
	}
	None
}

/// True when the first `count` segments of an address are zero.
fn zero_head(segments: &[u16], count: usize) -> bool {
	segments[..count].iter().all(|segment| *segment == 0)
}

/// An IPv6 address that carries an IPv4 address, as the IPv4 address it carries.
fn unmap(address: IpAddr) -> IpAddr {
	match address {
		IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
			Some(v4) => IpAddr::V4(v4),
			None => IpAddr::V6(v6),
		},
		IpAddr::V4(v4) => IpAddr::V4(v4),
	}
}

/// True when a rule that marks its destination private lifts this reason.
///
/// Private means a private network and nothing wider: the machine itself, the link (where a
/// cloud keeps its metadata address), the other metadata addresses, the reserved and the translated
/// ranges stay refused.
pub fn lifted_for_private(reason: Refused) -> bool {
	matches!(reason, Refused::Private | Refused::Shared)
}

/// The IPv4 address carried in four bytes of an IPv6 address.
fn embedded_v4(octets: &[u8; 16], at: usize) -> Ipv4Addr {
	Ipv4Addr::new(octets[at], octets[at + 1], octets[at + 2], octets[at + 3])
}

#[cfg(test)]
#[path = "address_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "address_admit_tests.rs"]
mod admit_tests;
