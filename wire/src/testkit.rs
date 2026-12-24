//! What the tests of this crate share.

use tokio::net::{TcpListener, TcpStream};

/// Two connected sockets: the connecting end first, the accepted end second.
pub(crate) async fn pair() -> (TcpStream, TcpStream) {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	let connecting = TcpStream::connect(addr).await.unwrap();
	let (accepted, _) = listener.accept().await.unwrap();
	(connecting, accepted)
}
