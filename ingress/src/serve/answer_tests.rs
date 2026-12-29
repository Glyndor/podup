use super::*;
use tokio::io::duplex;

#[tokio::test]
async fn a_refusal_has_no_body_and_closes() {
	let (mut near, mut far) = duplex(1024);
	let answering = tokio::spawn(async move { refuse(&mut far, 421).await });
	let mut got = String::new();
	near.read_to_string(&mut got).await.unwrap();
	assert_eq!(
		got,
		"HTTP/1.1 421 Misdirected Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
	);
	drop(near);
	answering.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_client_that_stays_is_left_after_a_second() {
	let (near, mut far) = duplex(1024);
	let start = tokio::time::Instant::now();
	linger(&mut far).await;
	assert!(start.elapsed() >= LINGER);
	drop(near);
}

#[tokio::test]
async fn no_refusal_names_the_software_behind_the_filter() {
	for status in [400, 403, 404, 408, 413, 421, 429, 431, 502, 503, 504] {
		let (mut near, mut far) = duplex(1024);
		let answering = tokio::spawn(async move { refuse(&mut far, status).await });
		let mut got = String::new();
		near.read_to_string(&mut got).await.unwrap();
		answering.await.unwrap();
		for line in got.lines().skip(1) {
			let name = line.split(':').next().unwrap_or_default();
			assert!(!crate::flow::revealing::reveals(name), "{status}: {line}");
		}
	}
}

#[test]
fn every_status_the_filter_sends_has_its_own_phrase() {
	for status in [
		400, 403, 404, 408, 413, 417, 421, 429, 431, 502, 503, 504, 505,
	] {
		assert_ne!(reason(status), "Error", "{status}");
	}
}
