use super::*;

fn networks() -> HashMap<String, PerNetworkOptions> {
	let options = PerNetworkOptions {
		aliases: vec!["web".into(), "api".into()],
		..Default::default()
	};
	HashMap::from([("p_default".to_string(), options)])
}

#[test]
fn a_one_off_loses_the_declared_aliases() {
	let mut n = networks();
	drop_service_aliases(true, &mut n);
	assert!(n["p_default"].aliases.is_empty());
}

#[test]
fn an_ordinary_service_container_keeps_them() {
	let mut n = networks();
	drop_service_aliases(false, &mut n);
	assert_eq!(n["p_default"].aliases, ["web", "api"]);
}
