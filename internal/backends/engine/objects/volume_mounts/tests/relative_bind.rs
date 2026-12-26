use super::super::has_relative_bind;
use super::*;

/// A long-form bind of `source`, with every other option unset.
fn long_bind(source: Option<&str>) -> VolumeMount {
	VolumeMount::Long {
		volume_type: VolumeType::Bind,
		source: source.map(String::from),
		target: "/app".into(),
		read_only: None,
		bind: None,
		volume: None,
		tmpfs: None,
		consistency: None,
	}
}

#[test]
fn only_a_bind_from_a_path_relative_to_the_project_is_relative() {
	let relative =
		|spec: &str| has_relative_bind(&svc_with_volumes(vec![VolumeMount::Short(spec.into())]));
	assert!(relative("./data:/app"));
	assert!(!relative("/srv/data:/app"));
	assert!(!relative("\\\\srv\\data:/app"));
	assert!(!relative("\\data:/app"));
	assert!(!relative("~/data:/app"));
	assert!(!relative("data:/app"));
	assert!(!relative("/data"));
	assert!(has_relative_bind(&svc_with_volumes(vec![long_bind(Some(
		"./data"
	))])));
	assert!(!has_relative_bind(&svc_with_volumes(vec![long_bind(
		Some("")
	)])));
	assert!(!has_relative_bind(&svc_with_volumes(vec![long_bind(None)])));
}

/// A long-form mount that is not a bind is not a relative bind, whatever its
/// source looks like, and a long-form bind of a bare name is relative to the
/// project as a `./` one is.
#[test]
fn a_long_form_bind_of_a_bare_name_is_relative_and_a_named_volume_is_not() {
	assert!(has_relative_bind(&svc_with_volumes(vec![long_bind(Some(
		"data"
	))])));
	let long_volume = |source: &str| VolumeMount::Long {
		volume_type: VolumeType::Volume,
		source: Some(source.into()),
		target: "/app".into(),
		read_only: None,
		bind: None,
		volume: None,
		tmpfs: None,
		consistency: None,
	};
	assert!(!has_relative_bind(&svc_with_volumes(vec![long_volume(
		"./x"
	)])));
	assert!(!has_relative_bind(&svc_with_volumes(vec![long_volume(
		"data"
	)])));
}
