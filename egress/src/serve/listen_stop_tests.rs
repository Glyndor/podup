use super::*;

use tokio::io::AsyncWriteExt;
use tokio::sync::oneshot;

use super::tests::{
	ask, example_network, read_all, start, tunnel, wait_until_idle, within, Out, Running,
};
use crate::serve::testkit::{listener, quick, rules, Fake};
use crate::serve::Limits;

/// Stopping the proxy by dropping its `serve` future closes the doors and cuts the tunnels.
#[tokio::test]
async fn dropping_serve_closes_the_doors_and_the_tunnels() {
	let (destination, to) = listener().await;
	let mut running: Running = start(
		"allow example.org 443\n",
		example_network(to),
		"10.89.50.2",
		Limits {
			idle: Duration::from_secs(30),
			drain: Duration::from_secs(30),
			..quick()
		},
	)
	.await;
	let (mut client, _upstream) = tunnel(&running, &destination, "example.org:443").await;
	running.served.abort();
	let _ = within(&mut running.served).await;
	timeout(Duration::from_secs(5), read_all(&mut client))
		.await
		.expect("the tunnel's client read ended within 5 seconds");
	timeout(Duration::from_secs(5), async {
		while running.doors.open() != 0 {
			sleep(Duration::from_millis(10)).await;
		}
	})
	.await
	.expect("the open connections were released within 5 seconds");
	match TcpStream::connect(running.address).await {
		Err(_) => {}
		Ok(mut stream) => {
			let answer = timeout(Duration::from_secs(5), read_all(&mut stream))
				.await
				.expect("the new connection ended within 5 seconds");
			assert!(answer.is_empty());
		}
	}
}

/// A stop closes both the proxy door and a forward door, and the answer is zero when nothing was open.
#[tokio::test]
async fn a_stop_with_two_doors_closes_both() {
	let (proxy, proxy_address) = listener().await;
	let (forward, forward_address) = listener().await;
	let forward_rule = rules("forward 5432 db.example.org 5432\n").forwards()[0].clone();
	let (sink, _writer) = Sink::with_queue(Out::default(), 64);
	let shared = Shared {
		rules: rules("allow example.org 443\n"),
		outside: Fake::default(),
		limits: quick(),
	};
	let doors = Doors::new(shared, IpAddr::from([10, 89, 50, 2]), sink);
	let (stop, receiver) = oneshot::channel::<()>();
	let doors_list = vec![(proxy, Door::Proxy), (forward, Door::Forward(forward_rule))];
	let served = tokio::spawn(serve(doors, doors_list, async {
		let _ = receiver.await;
	}));
	stop.send(()).expect("the proxy is still running");
	let cut = within(served).await.expect("the proxy task did not panic");
	assert_eq!(cut, 0);
	for address in [proxy_address, forward_address] {
		if let Ok(mut stream) = TcpStream::connect(address).await {
			assert!(read_all(&mut stream).await.is_empty());
		}
	}
}

/// Connections that ended on their own give their seats back while the proxy keeps serving.
#[tokio::test]
async fn connections_that_ended_are_forgotten_while_serving() {
	let (destination, to) = listener().await;
	let limits = Limits {
		connections: 2,
		..quick()
	};
	let running = start(
		"allow example.org 443\n",
		example_network(to),
		"10.89.50.2",
		limits,
	)
	.await;
	for _ in 0..6 {
		let (mut client, answer) = ask(running.address, "other.example:443").await;
		assert!(answer.starts_with(b"HTTP/1.1 403"), "answer: {answer:?}");
		let _ = read_all(&mut client).await;
		wait_until_idle(&running).await;
	}
	assert_eq!(running.doors.open(), 0);
	let (first_client, first_upstream) = tunnel(&running, &destination, "example.org:443").await;
	let (second_client, second_upstream) = tunnel(&running, &destination, "example.org:443").await;
	assert_eq!(running.doors.open(), 2);
	drop(first_client);
	drop(first_upstream);
	drop(second_client);
	drop(second_upstream);
	wait_until_idle(&running).await;
	running.stop.send(()).expect("the proxy is still running");
	let cut = within(running.served)
		.await
		.expect("the proxy task did not panic");
	assert_eq!(cut, 0);
}

/// Connections still open when the drain time runs out are cut, and the answer counts them.
#[tokio::test]
async fn the_cut_connections_are_counted() {
	let (destination, to) = listener().await;
	let limits = Limits {
		drain: Duration::from_millis(300),
		idle: Duration::from_secs(5),
		..quick()
	};
	let running = start(
		"allow example.org 443\n",
		example_network(to),
		"10.89.50.2",
		limits,
	)
	.await;
	let (mut first, _first_upstream) = tunnel(&running, &destination, "example.org:443").await;
	let (mut second, _second_upstream) = tunnel(&running, &destination, "example.org:443").await;
	running.stop.send(()).expect("the proxy is still running");
	let cut = within(running.served)
		.await
		.expect("the proxy task did not panic");
	assert_eq!(cut, 2);
	assert!(read_all(&mut first).await.is_empty());
	assert!(read_all(&mut second).await.is_empty());
}

/// Only the connections still open when the drain time runs out are counted; one that ended on its own is not.
#[tokio::test]
async fn only_the_connections_still_open_are_counted() {
	let (destination, to) = listener().await;
	let limits = Limits {
		drain: Duration::from_millis(400),
		idle: Duration::from_secs(30),
		..quick()
	};
	let running = start(
		"allow example.org 443\n",
		example_network(to),
		"10.89.50.2",
		limits,
	)
	.await;
	let (first_client, first_upstream) = tunnel(&running, &destination, "example.org:443").await;
	let (mut second_client, _second_upstream) =
		tunnel(&running, &destination, "example.org:443").await;
	running.stop.send(()).expect("the proxy is still running");
	drop(first_client);
	drop(first_upstream);
	let cut = within(running.served)
		.await
		.expect("the proxy task did not panic");
	assert_eq!(cut, 1);
	assert!(read_all(&mut second_client).await.is_empty());
}

/// A connection that has sent nothing yet is served like any other, so a stop cuts it after the drain time.
#[tokio::test]
async fn a_connection_that_has_not_asked_yet_is_cut_too() {
	let (_destination, to) = listener().await;
	let limits = Limits {
		head: Duration::from_secs(30),
		drain: Duration::from_millis(400),
		idle: Duration::from_secs(30),
		..quick()
	};
	let running = start(
		"allow example.org 443\n",
		example_network(to),
		"10.89.50.2",
		limits,
	)
	.await;
	let mut client = within(TcpStream::connect(running.address))
		.await
		.expect("the proxy accepts");
	timeout(Duration::from_secs(5), async {
		while running.doors.open() != 1 {
			sleep(Duration::from_millis(10)).await;
		}
	})
	.await
	.expect("the silent connection is being served within 5 seconds");
	let started = Instant::now();
	running.stop.send(()).expect("the proxy is still running");
	let cut = within(running.served)
		.await
		.expect("the proxy task did not panic");
	let waited = started.elapsed();
	assert_eq!(cut, 1);
	assert!(waited > Duration::from_millis(300), "waited {waited:?}");
	assert!(waited < Duration::from_secs(5), "waited {waited:?}");
	assert!(read_all(&mut client).await.is_empty());
}

/// A stop counts the open connections on every door: one tunnel on the proxy door and one on a forward door.
#[tokio::test]
async fn connections_on_every_door_are_counted() {
	let (destination, to) = listener().await;
	let (forward_destination, forward_to) = listener().await;
	let (proxy, proxy_address) = listener().await;
	let (forward, forward_address) = listener().await;
	let body = "allow example.org 443\nforward 5432 db.example.org 5432\n";
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34"])
		.route("93.184.216.34:443", to)
		.name("db.example.org", &["93.184.216.34"])
		.route("93.184.216.34:5432", forward_to);
	let forward_rule = rules(body).forwards()[0].clone();
	let limits = Limits {
		drain: Duration::from_millis(400),
		idle: Duration::from_secs(30),
		..quick()
	};
	let (sink, _writer) = Sink::with_queue(Out::default(), 64);
	let shared = Shared {
		rules: rules(body),
		outside: fake,
		limits,
	};
	let doors = Doors::new(shared, IpAddr::from([10, 89, 50, 2]), sink);
	let (stop, receiver) = oneshot::channel::<()>();
	let listeners = vec![(proxy, Door::Proxy), (forward, Door::Forward(forward_rule))];
	let served = tokio::spawn(serve(doors.clone(), listeners, async {
		let _ = receiver.await;
	}));
	let (_proxy_client, answer) = ask(proxy_address, "example.org:443").await;
	assert!(answer.starts_with(b"HTTP/1.1 200"), "answer: {answer:?}");
	let (_proxy_upstream, _) = within(destination.accept())
		.await
		.expect("the destination accepts");
	let mut forward_client = within(TcpStream::connect(forward_address))
		.await
		.expect("the forward accepts");
	within(forward_client.write_all(b"hello"))
		.await
		.expect("the client writes");
	let (_forward_upstream, _) = within(forward_destination.accept())
		.await
		.expect("the destination accepts");
	timeout(Duration::from_secs(5), async {
		while doors.open() != 2 {
			sleep(Duration::from_millis(10)).await;
		}
	})
	.await
	.expect("both connections are being served within 5 seconds");
	stop.send(()).expect("the proxy is still running");
	let cut = within(served).await.expect("the proxy task did not panic");
	assert_eq!(cut, 2);
}
