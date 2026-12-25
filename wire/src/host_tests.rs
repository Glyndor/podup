use super::*;

#[test]
fn a_name_is_lowercased_and_loses_its_dot() {
	assert_eq!(
		normalise_host("Example.COM."),
		Ok(Host::Name("example.com".to_string()))
	);
}

#[test]
fn a_label_holds_63_bytes_and_not_64() {
	assert!(normalise_host(&"a".repeat(63)).is_ok());
	assert_eq!(normalise_host(&"a".repeat(64)), Err(HostError::BadLabel));
}

#[test]
fn a_short_form_of_an_address_is_refused() {
	assert_eq!(normalise_host("127.1"), Err(HostError::NumericLabel));
}

#[test]
fn a_mapped_address_becomes_ipv4() {
	assert_eq!(
		normalise_host("[::ffff:203.0.113.7]"),
		Ok(Host::Address(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7))))
	);
}

#[test]
fn a_port_is_from_1_to_65535() {
	assert_eq!(parse_port("65535"), Some(65535));
	for text in ["0", "65536", "", "+1"] {
		assert_eq!(parse_port(text), None, "{text:?}");
	}
}

#[test]
fn a_hex_looking_label_that_is_not_the_last_is_kept() {
	assert_eq!(
		normalise_host("0xcafe.example.com"),
		Ok(Host::Name("0xcafe.example.com".to_string()))
	);
}

#[test]
fn a_name_of_254_bytes_is_refused() {
	let text = "aa.".repeat(84) + "aa";
	assert_eq!(text.len(), 254);
	assert_eq!(normalise_host(&text), Err(HostError::TooLong));
}

#[test]
fn a_name_of_253_bytes_is_accepted() {
	let text = "aa.".repeat(83) + "aaaa";
	assert_eq!(text.len(), 253);
	assert_eq!(normalise_host(&text), Ok(Host::Name(text.clone())));
}

#[test]
fn a_dotted_quad_is_read_as_an_address() {
	assert_eq!(
		normalise_host("127.0.0.1"),
		Ok(Host::Address(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))))
	);
}

#[test]
fn a_bracketed_text_that_is_not_an_address_is_refused() {
	assert_eq!(
		normalise_host("[not-an-address]"),
		Err(HostError::BadAddress)
	);
}

#[test]
fn a_bracketed_loopback_stays_ipv6() {
	assert_eq!(
		normalise_host("[::1]"),
		Ok(Host::Address(IpAddr::V6(Ipv6Addr::LOCALHOST)))
	);
}

#[test]
fn an_empty_host_is_refused() {
	assert_eq!(normalise_host(""), Err(HostError::Empty));
	assert_eq!(normalise_host("."), Err(HostError::Empty));
}

#[test]
fn a_number_in_the_last_label_is_refused() {
	assert_eq!(normalise_host("example.123"), Err(HostError::NumericLabel));
}

#[test]
fn a_label_with_a_non_ascii_letter_is_refused() {
	assert_eq!(normalise_host("bücher.example"), Err(HostError::BadLabel));
}

#[test]
fn an_empty_label_is_refused() {
	assert_eq!(normalise_host("a..b"), Err(HostError::BadLabel));
}

#[test]
fn a_hex_last_label_is_refused_in_either_case() {
	assert_eq!(normalise_host("example.0x1f"), Err(HostError::NumericLabel));
	assert_eq!(normalise_host("example.0X1F"), Err(HostError::NumericLabel));
}

#[test]
fn an_unbracketed_ipv6_address_is_read() {
	assert_eq!(
		normalise_host("::1"),
		Ok(Host::Address(IpAddr::V6(Ipv6Addr::LOCALHOST)))
	);
}

#[test]
fn a_port_with_leading_zeros_reads_as_its_number() {
	assert_eq!(parse_port("00080"), Some(80));
}

#[test]
fn a_port_with_a_line_end_or_a_space_is_refused() {
	for text in ["80\r\n", "80\n", " 80"] {
		assert_eq!(parse_port(text), None, "{text:?}");
	}
}
