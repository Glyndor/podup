//! A generated container unit carries the config hash the create path computes
//! for its service, so the container Quadlet starts is recognised as podup's.

use std::collections::HashMap;

use crate::engine::container::{config_hash, effective_env};
use crate::parse_str;
use crate::quadlet::generate_at;
use crate::quadlet::tests::unit_named;

const FILE: &str = "services:\n  web:\n    image: nginx\n    environment:\n      MODE: prod\n";

#[test]
fn a_generated_container_carries_the_config_hash_of_its_service() {
	let file = parse_str(FILE).unwrap();
	let base = std::path::Path::new("/srv/app");
	let service = &file.services["web"];
	let env = effective_env(service, base, &[]).unwrap();
	let expected = config_hash(service, &file, "proj", base, &HashMap::new(), &env).unwrap();
	let out = generate_at(&file, "proj", base);
	let web = unit_named(&out, "proj-web.container");
	assert!(
		web.contents
			.contains(&format!("\nLabel=podup.config-hash={expected}\n")),
		"the unit does not carry the config hash of its service: {}",
		web.contents
	);
}
