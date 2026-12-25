//! Which address a request comes from: the peer, or what a declared proxy says.

use std::net::IpAddr;

use crate::net::Net;

/// The client address, and whether the peer is a trusted proxy.
pub fn identify(trusted: &[Net], peer: IpAddr, fields: &[(String, Vec<u8>)]) -> (IpAddr, bool) {
	let peer = peer.to_canonical();
	let known = |address: IpAddr| trusted.iter().any(|net| net.contains(address));
	if !known(peer) {
		return (peer, false);
	}
	let chain: Vec<&[u8]> = fields
		.iter()
		.filter(|(name, _)| name.eq_ignore_ascii_case("x-forwarded-for"))
		.flat_map(|(_, value)| value.split(|b| *b == b','))
		.collect();
	for entry in chain.iter().rev() {
		let address = std::str::from_utf8(entry)
			.ok()
			.and_then(|text| text.trim().parse::<IpAddr>().ok());
		match address {
			None => break,
			Some(address) if !known(address) => return (address.to_canonical(), true),
			Some(_) => {}
		}
	}
	(peer, true)
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
