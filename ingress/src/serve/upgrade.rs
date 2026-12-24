//! Bytes both ways after a switch of protocols, within the idle and lifetime limits.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use podup_wire::relay::relay;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::time::timeout;

use super::answer::within;
use crate::flow::body::send;
use crate::policy::Limits;

/// Hands the client the 101 in `first` and the upstream what the client sent ahead, then relays until a side ends,
/// both are silent, or the lifetime is over. The maximum lifetime starts when the upstream's accepted 101 head has
/// been parsed and includes both handover writes. The caller closes both by dropping them. `false` when the 101 did
/// not reach the client.
pub(crate) async fn run(
	client: &mut TcpStream,
	upstream: &mut TcpStream,
	first: &[u8],
	held: &[u8],
	limits: &Limits,
) -> bool {
	let idle = limits
		.upgrade_idle
		.unwrap_or_else(|| Duration::from_secs(u64::from(u32::MAX)));
	// Whether the 101 went out whole; a lifetime that ends later than that does not change the answer.
	let delivered = AtomicBool::new(false);
	let whole = async {
		if send(client, first, limits.response_idle).await.is_err() {
			return false;
		}
		delivered.store(true, Ordering::SeqCst);
		if matches!(timeout(idle, upstream.write_all(held)).await, Ok(Ok(()))) {
			relay(client, upstream, idle).await;
		}
		true
	};
	within(limits.upgrade_max, whole)
		.await
		.unwrap_or_else(|| delivered.load(Ordering::SeqCst))
}

#[cfg(test)]
#[path = "upgrade_tests.rs"]
mod tests;
