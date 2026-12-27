use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadBuf};

use super::pump_bytes;

/// A caller's stdin from a terminal that hung up: every read reports end of
/// file and counts itself. After 50 reads it stops answering, so a loop that
/// keeps reading ends the test rather than running for ever.
struct HungUp {
	reads: Arc<AtomicUsize>,
}

impl tokio::io::AsyncRead for HungUp {
	fn poll_read(
		self: Pin<&mut Self>,
		_cx: &mut Context<'_>,
		_buf: &mut ReadBuf<'_>,
	) -> Poll<io::Result<()>> {
		let n = self.reads.fetch_add(1, Ordering::SeqCst) + 1;
		if n > 50 {
			return Poll::Pending;
		}
		// Nothing is filled in: a read that adds no bytes is end of file.
		Poll::Ready(Ok(()))
	}
}

/// After end of file on stdin, the loop stops reading it. The session stays
/// silent here, so only the stdin branch could make the loop run again.
#[tokio::test]
async fn a_hung_up_stdin_is_read_once_and_not_in_a_loop() {
	let (_peer, session) = tokio::io::duplex(64);
	let reads = Arc::new(AtomicUsize::new(0));
	let stdin = HungUp {
		reads: reads.clone(),
	};
	let _ = tokio::time::timeout(
		Duration::from_millis(200),
		pump_bytes(
			session,
			stdin,
			tokio::io::sink(),
			futures_util::stream::pending::<(u16, u16)>(),
			|_, _| async {},
		),
	)
	.await;
	assert_eq!(
		reads.load(Ordering::SeqCst),
		1,
		"the stdin that reported end of file was read again"
	);
}

/// The closest legitimate input still reaches the session: a line typed on
/// stdin is written to it, and the loop keeps running until the session ends.
#[tokio::test]
async fn a_typed_line_reaches_the_session() {
	let (mut peer, session) = tokio::io::duplex(64);
	let pump = tokio::spawn(pump_bytes(
		session,
		std::io::Cursor::new(b"ls\n".to_vec()),
		tokio::io::sink(),
		futures_util::stream::pending::<(u16, u16)>(),
		|_, _| async {},
	));
	let mut got = [0u8; 3];
	tokio::time::timeout(Duration::from_secs(2), peer.read_exact(&mut got))
		.await
		.expect("the line arrives")
		.expect("the session is readable");
	assert_eq!(&got, b"ls\n");
	pump.abort();
}

/// Output written before the session ends reaches stdout, and stdin ending first
/// does not stop it: the session is told end of input when stdin ends.
#[tokio::test]
async fn output_after_stdin_ends_still_reaches_stdout_and_the_session_sees_end_of_input() {
	let (mut peer, session) = tokio::io::duplex(64);
	let (mut shown, stdout) = tokio::io::duplex(64);
	let pump = pump_bytes(
		session,
		tokio::io::empty(),
		stdout,
		futures_util::stream::pending::<(u16, u16)>(),
		|_, _| async {},
	);
	let caller = async {
		let mut buf = [0u8; 8];
		let read = peer.read(&mut buf).await.expect("the session is readable");
		assert_eq!(read, 0, "stdin ended, so the session must see end of input");
		peer.write_all(b"bye")
			.await
			.expect("the session is writable");
		drop(peer);
	};
	let (result, ()) =
		tokio::time::timeout(Duration::from_secs(2), async { tokio::join!(pump, caller) })
			.await
			.expect("the session ends once the peer is gone");
	result.expect("the pump ends cleanly");
	let mut got = Vec::new();
	shown
		.read_to_end(&mut got)
		.await
		.expect("stdout is readable");
	assert_eq!(got, b"bye");
}

/// A window size that arrives while the session runs is handed to the resize
/// handler.
#[tokio::test]
async fn a_resize_reaches_the_handler_while_the_session_runs() {
	use futures_util::StreamExt;

	let (peer, session) = tokio::io::duplex(64);
	let seen = std::cell::RefCell::new(Vec::new());
	let resizes =
		futures_util::stream::iter(vec![(50u16, 120u16)]).chain(futures_util::stream::pending());
	let pump = pump_bytes(
		session,
		tokio::io::empty(),
		tokio::io::sink(),
		resizes,
		|rows, cols| {
			seen.borrow_mut().push((rows, cols));
			std::future::ready(())
		},
	);
	let caller = async {
		while seen.borrow().is_empty() {
			tokio::task::yield_now().await;
		}
		drop(peer);
	};
	let (result, ()) =
		tokio::time::timeout(Duration::from_secs(2), async { tokio::join!(pump, caller) })
			.await
			.expect("the session ends once the peer is gone");
	result.expect("the pump ends cleanly");
	assert_eq!(*seen.borrow(), vec![(50, 120)]);
}
