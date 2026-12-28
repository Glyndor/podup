use crate::error::Kind;
use crate::{Error, Value};

#[test]
fn the_public_names_are_this_crates_own() {
	let value = crate::from_str::<Value>("a: 1").expect("valid");
	assert!(matches!(value, Value::Mapping(_)), "{value:?}");
	assert_eq!(
		<Error as serde::de::Error>::custom("m").kind(),
		Kind::Custom
	);
}
