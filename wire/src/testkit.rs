//! What the tests of this crate share.

use std::io::{self, ErrorKind};

use tokio::net::{TcpListener, TcpStream};

/// Checks that a read found nothing more and then the end of a stream whose peer was closed while bytes were still on
/// their way to it. That close is a reset: Linux still shows the end of the stream, another stack may report the reset
/// itself. Takes what the read returned, so the read and its time bound stay with the caller.
pub(crate) fn assert_ended(read: io::Result<usize>) {
	match read {
		Ok(0) => {}
		Ok(count) => panic!("the stream did not end: {count} bytes arrived"),
		Err(err) => assert!(
			matches!(
				err.kind(),
				ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
			),
			"{err}"
		),
	}
}

/// Two connected sockets: the connecting end first, the accepted end second.
pub(crate) async fn pair() -> (TcpStream, TcpStream) {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	let connecting = TcpStream::connect(addr).await.unwrap();
	let (accepted, _) = listener.accept().await.unwrap();
	(connecting, accepted)
}

#[cfg(test)]
#[path = "testkit_tests.rs"]
mod tests;
