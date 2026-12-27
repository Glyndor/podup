//! I assert the exact JSON of user namespace mappings.

use super::{IdMappingOptions, Namespace};

#[test]
fn explicit_mapping_serializes_exact_json() {
	let json = serde_json::to_string(&IdMappingOptions::explicit(131_073, 1024)).unwrap();
	assert_eq!(
		json,
		r#"{"HostUIDMapping":false,"HostGIDMapping":false,"AutoUserNs":false,"AutoUserNsOpts":{"Size":0},"UIDMap":[{"container_id":0,"host_id":131073,"size":1024}],"GIDMap":[{"container_id":0,"host_id":131073,"size":1024}]}"#
	);
}

#[test]
fn auto_mapping_serializes_exact_json_without_maps() {
	let namespace = Namespace::parse("auto:size=1024");
	let options = namespace.id_mappings().unwrap().unwrap();
	let json = serde_json::to_string(&options).unwrap();
	assert_eq!(
		json,
		r#"{"HostUIDMapping":false,"HostGIDMapping":false,"AutoUserNs":true,"AutoUserNsOpts":{"Size":1024}}"#
	);
}

#[test]
fn private_namespace_serializes_exact_json() {
	let json = serde_json::to_string(&Namespace::new("private")).unwrap();
	assert_eq!(json, r#"{"nsmode":"private"}"#);
}
