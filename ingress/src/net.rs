//! An address or a network in slash notation.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// A network: an address with no host bits set, and how many bits name the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Net {
	addr: IpAddr,
	bits: u8,
}

impl Net {
	/// Reads `address` or `address/bits`. `None` for anything else, and for host bits that are not zero.
	pub fn parse(text: &str) -> Option<Net> {
		let (address, bits) = match text.split_once('/') {
			Some((address, bits)) => (address, Some(bits)),
			None => (text, None),
		};
		let addr = address.parse::<IpAddr>().ok()?.to_canonical();
		let width: u8 = if addr.is_ipv4() { 32 } else { 128 };
		let bits = match bits {
			None => width,
			Some(text) => {
				if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
					return None;
				}
				text.parse::<u8>().ok().filter(|bits| *bits <= width)?
			}
		};
		(masked(addr, bits) == addr).then_some(Net { addr, bits })
	}

	/// Whether the address is inside this network. An IPv4-mapped address is read as IPv4.
	pub fn contains(&self, address: IpAddr) -> bool {
		let address = address.to_canonical();
		address.is_ipv4() == self.addr.is_ipv4() && masked(address, self.bits) == self.addr
	}
}

/// The address with every bit after the first `bits` set to zero.
fn masked(address: IpAddr, bits: u8) -> IpAddr {
	match address {
		IpAddr::V4(v4) => {
			let mask = u32::MAX
				.checked_shl(32 - u32::from(bits.min(32)))
				.unwrap_or(0);
			IpAddr::V4(Ipv4Addr::from(u32::from(v4) & mask))
		}
		IpAddr::V6(v6) => {
			let mask = u128::MAX
				.checked_shl(128 - u32::from(bits.min(128)))
				.unwrap_or(0);
			IpAddr::V6(Ipv6Addr::from(u128::from(v6) & mask))
		}
	}
}

#[cfg(test)]
#[path = "net_tests.rs"]
mod tests;
