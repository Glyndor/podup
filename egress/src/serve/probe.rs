//! Who is outside. The proxy listens on every IPv4 address it has, and one of them is on the network it leaves
//! through. A client is judged by the address the proxy would answer it from: one that is answered from the outbound
//! address did not come from the service the proxy serves, whatever address it connected to.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

/// An address nobody answers at (it is reserved for documentation); only the route to it matters.
const FAR: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));
/// The port the datagram socket is pointed at. Nothing is sent to it.
const PORT: u16 = 9;

/// The address this machine leaves from. An error when it has no way out: a proxy that cannot tell where the
/// outside is must not run.
pub(crate) fn outbound() -> io::Result<IpAddr> {
	let address = answers_from(FAR)?;
	if address.is_unspecified() || address.is_loopback() {
		return Err(io::Error::other("no address faces the outside"));
	}
	Ok(address)
}

/// The address this machine would answer `peer` from. Asking sends nothing: a datagram socket is pointed at the
/// peer and its local address is read. Only an IPv4 peer has an answer.
pub(crate) fn answers_from(peer: IpAddr) -> io::Result<IpAddr> {
	let IpAddr::V4(peer) = peer.to_canonical() else {
		return Err(io::Error::other("only IPv4 clients are served"));
	};
	let socket = UdpSocket::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0))?;
	socket.connect(SocketAddr::new(IpAddr::V4(peer), PORT))?;
	Ok(socket.local_addr()?.ip())
}

/// Whether a client is turned away at the door. `peer` is its address, `local` the address it connected to,
/// `outbound` the address the proxy leaves from, and `back` the address the proxy would answer the client from.
pub(crate) fn outside(
	peer: IpAddr,
	local: IpAddr,
	outbound: IpAddr,
	back: &io::Result<IpAddr>,
) -> bool {
	if !peer.to_canonical().is_ipv4() {
		return true;
	}
	if local.to_canonical() == outbound {
		return true;
	}
	match back {
		Ok(address) => address.to_canonical() == outbound,
		Err(_) => true,
	}
}
