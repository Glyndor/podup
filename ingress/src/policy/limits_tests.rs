use super::*;

fn given(lines: &[(&str, &str)]) -> Result<Limits, String> {
	let mut given = Given::default();
	for (name, value) in lines {
		given.set(name, value)?;
	}
	given.resolve().map_err(str::to_string)
}

#[test]
fn the_starting_values() {
	let limits = given(&[]).unwrap();
	assert_eq!(limits.head_bytes, Some(16_384));
	assert_eq!(limits.body_bytes, Some(1_048_576));
	assert_eq!(limits.connections, Some(256));
	assert_eq!(limits.upgrade_max, Some(Duration::from_secs(3600)));
	assert_eq!(limits.rate, None);
	assert_eq!(limits.client_connections, None);
	assert_eq!(limits.client_rate, None);
	assert_eq!(limits.client_table, 4096);
	assert_eq!(limits.client_v6_prefix, 64);
}

#[test]
fn the_ends_of_a_range_and_off() {
	assert_eq!(given(&[("body-bytes", "1")]).unwrap().body_bytes, Some(1));
	assert_eq!(
		given(&[("body-bytes", "1099511627776")])
			.unwrap()
			.body_bytes,
		Some(1_099_511_627_776)
	);
	assert_eq!(given(&[("body-bytes", "off")]).unwrap().body_bytes, None);
}

#[test]
fn outside_the_range_is_refused() {
	let reason = "limit body-bytes must be from 1 to 1099511627776 or off";
	for value in ["0", "1099511627777", "99999999999999999999", "x", "+1"] {
		assert_eq!(given(&[("body-bytes", value)]).unwrap_err(), reason);
	}
	assert_eq!(
		given(&[("client-table", "off")]).unwrap_err(),
		"limit client-table must be from 16 to 1048576"
	);
}

#[test]
fn a_rate_has_a_period_and_a_burst() {
	let limits = given(&[("client-rate", "30/m")]).unwrap();
	assert_eq!(
		limits.client_rate,
		Some(Rate {
			count: 30,
			per_secs: 60,
			burst: 30,
			interval_us: 2_000_000
		})
	);
	let limits = given(&[("burst", "2"), ("rate", "1/h")]).unwrap();
	assert_eq!(
		limits.rate,
		Some(Rate {
			count: 1,
			per_secs: 3600,
			burst: 2,
			interval_us: 3_600_000_000
		})
	);
	assert!(given(&[("rate", "1/s")]).is_err());
}

#[test]
fn a_burst_needs_its_rate() {
	assert_eq!(
		given(&[("burst", "5")]).unwrap_err(),
		"limit burst needs limit rate"
	);
	assert_eq!(
		given(&[("client-burst", "5")]).unwrap_err(),
		"limit client-burst needs limit client-rate"
	);
}

#[test]
fn every_rate_of_the_range_has_an_interval() {
	let interval = |value| {
		given(&[("rate", value)])
			.unwrap()
			.rate
			.map(|rate| rate.interval_us)
	};
	assert_eq!(interval("100000"), Some(10));
	assert_eq!(interval("100/m"), Some(600_000));
	assert_eq!(interval("7/h"), Some(514_285_715));
	assert_eq!(interval("1"), Some(1_000_000));
	assert!(given(&[("rate", "100001")]).is_err());
}

#[test]
fn the_bytes_held_for_an_upgrade_are_always_bounded() {
	let held = |value| given(&[("upgrade-hold-bytes", value)]);
	assert_eq!(given(&[]).unwrap().upgrade_hold_bytes, 4096);
	assert_eq!(held("0").unwrap().upgrade_hold_bytes, 0);
	assert_eq!(held("65536").unwrap().upgrade_hold_bytes, 65_536);
	for value in ["65537", "off"] {
		assert_eq!(
			held(value).unwrap_err(),
			"limit upgrade-hold-bytes must be from 0 to 65536"
		);
	}
}

#[test]
fn unknown_and_repeated_names() {
	assert_eq!(given(&[("speed", "1")]).unwrap_err(), "unknown limit");
	assert_eq!(
		given(&[("headers", "1"), ("headers", "2")]).unwrap_err(),
		"limit headers is given twice"
	);
}

#[test]
fn a_rate_in_an_hour_has_a_36_millisecond_interval() {
	let got = given(&[("rate", "100000/h"), ("burst", "100000")]).unwrap();
	let rate = got.rate.expect("a rate");
	assert_eq!(
		(rate.count, rate.per_secs, rate.burst),
		(100_000, 3600, 100_000)
	);
	assert_eq!(rate.interval_us, 36_000);
}

#[test]
fn a_rate_with_no_period_is_a_range_error() {
	assert!(given(&[("rate", "1/")]).is_err());
}

#[test]
fn connect_secs_off_resolves_to_no_connect_deadline() {
	assert_eq!(given(&[("connect-secs", "off")]).unwrap().connect, None);
}

#[test]
fn a_v6_prefix_of_zero_is_refused() {
	assert!(given(&[("client-v6-prefix", "0")]).is_err());
}

#[test]
fn head_bytes_can_be_switched_off_as_the_table_says() {
	assert_eq!(given(&[("head-bytes", "off")]).unwrap().head_bytes, None);
	assert_eq!(
		given(&[("response-head-bytes", "off")])
			.unwrap()
			.response_head_bytes,
		None
	);
}

#[test]
fn a_client_table_below_16_is_a_range_error() {
	assert!(given(&[("client-table", "15")]).is_err());
}

#[test]
fn a_burst_with_no_rate_is_refused_when_the_limits_resolve() {
	let got = given(&[("rate", "off"), ("burst", "5")]);
	assert_eq!(got.err(), Some("limit burst needs limit rate".to_string()));
}

#[test]
fn response_secs_starts_at_an_hour_and_takes_off() {
	assert_eq!(
		given(&[]).unwrap().response,
		Some(Duration::from_secs(3600))
	);
	assert_eq!(given(&[("response-secs", "off")]).unwrap().response, None);
}

#[test]
fn response_secs_is_bounded_from_1_to_a_day() {
	assert!(given(&[("response-secs", "0")]).is_err());
	assert!(given(&[("response-secs", "86401")]).is_err());
	assert_eq!(
		given(&[("response-secs", "86400")]).unwrap().response,
		Some(Duration::from_secs(86_400))
	);
}
