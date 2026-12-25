//! The signal that ends a proxy: the process is told to stop by a terminate or an interrupt.

use std::future::Future;
use std::io;

/// Ends when the process is told to stop.
#[cfg(unix)]
pub fn stopped() -> io::Result<impl Future<Output = ()>> {
	use tokio::signal::unix::{signal, SignalKind};
	let mut terminate = signal(SignalKind::terminate())?;
	let mut interrupt = signal(SignalKind::interrupt())?;
	Ok(async move {
		tokio::select! {
			_ = terminate.recv() => {}
			_ = interrupt.recv() => {}
		}
	})
}

/// Ends when the process is told to stop.
#[cfg(not(unix))]
pub fn stopped() -> io::Result<impl Future<Output = ()>> {
	Ok(async {
		let _ = tokio::signal::ctrl_c().await;
	})
}

#[cfg(test)]
#[path = "stop_tests.rs"]
mod tests;
