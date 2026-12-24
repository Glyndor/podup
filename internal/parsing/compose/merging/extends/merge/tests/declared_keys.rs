//! The raw presence of a list key is carried through `extends:`: a key the
//! base file declared stays declared for the service that extends it.

use super::*;

#[test]
fn an_explicit_empty_list_in_the_base_is_declared_through_extends() {
	let yaml = r#"
services:
  base:
    image: alpine
    cap_drop: []
  app:
    extends: base
"#;
	let file = parse_str(yaml).unwrap();
	assert!(file.services["app"].declared("cap_drop"));
	assert!(file.services["app"].cap_drop.is_empty());
}

#[test]
fn an_extending_service_that_sets_the_list_keeps_the_base_declaration() {
	let yaml = r#"
services:
  base:
    image: alpine
    cap_drop: []
  app:
    extends: base
    cap_drop: [ALL]
"#;
	let file = parse_str(yaml).unwrap();
	assert!(file.services["app"].declared("cap_drop"));
	assert_eq!(file.services["app"].cap_drop, ["ALL"]);
}

#[test]
fn declared_empty_lists_on_both_sides_stay_declared_and_empty() {
	let yaml = r#"
services:
  base:
    image: alpine
    cap_drop: []
  app:
    extends: base
    cap_drop: []
"#;
	let file = parse_str(yaml).unwrap();
	assert!(file.services["app"].declared("cap_drop"));
	assert!(file.services["app"].cap_drop.is_empty());
}

#[test]
fn declarations_of_different_keys_are_kept_apart_through_extends() {
	let yaml = r#"
services:
  base:
    image: alpine
    cap_drop: []
  app:
    extends: base
    tmpfs: []
"#;
	let file = parse_str(yaml).unwrap();
	assert!(file.services["app"].declared("cap_drop"));
	assert!(file.services["app"].declared("tmpfs"));
	assert!(!file.services["app"].declared("security_opt"));
}
