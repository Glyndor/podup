use std::fs;
use std::path::{Path, PathBuf};

use super::super::super::tests::report_in;

const CHECK: &str = "framework_without_ingress_filter";

const PHP_DIGEST: &str = "sha256:012bc9762d3d93fd7972c69b6d6bc44d18a8e8021a76633926e84e4bb3ecd0f0";

/// No filter at all.
const NO_FILTER: &str = "";

/// A filter with a policy and no pack: the baseline rules only.
const BASELINE: &str = "    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 8080\n      publish: \"127.0.0.1:8080\"\n";

/// A filter that selects the `php` pack.
fn php_pack() -> String {
	format!("    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 8080\n      publish: \"127.0.0.1:8080\"\n      pack: {{name: php, version: \"1.1.0\", digest: \"{PHP_DIGEST}\"}}\n")
}

const DJANGO: &[(&str, &str)] = &[(
	"manage.py",
	"import os\nos.environ.setdefault('DJANGO_SETTINGS_MODULE', 'shop.settings')\n",
)];

const LARAVEL: &[(&str, &str)] = &[
	("artisan", "#!/usr/bin/env php\n"),
	(
		"composer.json",
		r#"{"require":{"laravel/framework":"^11.0"}}"#,
	),
];

const WORDPRESS: &[(&str, &str)] = &[("wp-config.php", "<?php\n")];

const PHP: &[(&str, &str)] = &[("index.php", "<?php\n")];

/// A built service `web` that publishes port 8080, with the given filter lines.
fn app(ports: bool, filter: &str) -> String {
	let mut yaml = String::from("services:\n  web:\n    build: .\n");
	if ports {
		yaml.push_str("    ports: [\"8080:8080\"]\n");
	}
	yaml.push_str(filter);
	yaml
}

/// A service `web` from the given image, with no build, that publishes port 8080.
fn image_app(image: &str) -> String {
	format!("services:\n  web:\n    image: {image}\n    ports: [\"8080:8080\"]\n")
}

fn reported(yaml: &str, dir: &Path) -> Vec<String> {
	report_in(yaml, dir)
		.into_iter()
		.filter(|f| f.check == CHECK)
		.map(|f| f.reason)
		.collect()
}

/// A project directory holding the given files.
fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
	let dir = tempfile::tempdir().unwrap();
	for (name, text) in files {
		fs::write(dir.path().join(name), text).unwrap();
	}
	dir
}

/// Checks the three products that take the `php` pack: reported with no
/// filter, still reported with the baseline only, silent with the pack, and
/// silent without a published port.
fn php_pack_family(files: &[(&str, &str)], product: &str) {
	let dir = project(files);
	let found = reported(&app(true, NO_FILTER), dir.path());
	assert_eq!(found.len(), 1, "{product}: {found:?}");
	assert!(
		found[0].starts_with(&format!("serves {product} on a published port")),
		"{}",
		found[0]
	);
	assert!(found[0].contains("php pack"), "{}", found[0]);
	assert_eq!(
		reported(&app(false, BASELINE), dir.path()).len(),
		1,
		"{product}"
	);
	assert!(
		reported(&app(false, &php_pack()), dir.path()).is_empty(),
		"{product}"
	);
	assert!(
		reported(&app(false, NO_FILTER), dir.path()).is_empty(),
		"{product}"
	);
}

#[test]
fn a_published_django_app_is_reported_and_any_filter_silences_it() {
	let dir = project(DJANGO);
	let found = reported(&app(true, NO_FILTER), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(
		found[0].starts_with("serves Django on a published port"),
		"{}",
		found[0]
	);
	assert!(reported(&app(true, BASELINE), dir.path()).is_empty());
	assert!(reported(&app(true, &php_pack()), dir.path()).is_empty());
	assert!(reported(&app(false, NO_FILTER), dir.path()).is_empty());
}

#[test]
fn a_django_app_behind_the_baseline_ingress_gives_nothing_without_ports() {
	let dir = project(DJANGO);
	assert!(reported(&app(false, BASELINE), dir.path()).is_empty());
}

#[test]
fn a_published_laravel_app_is_reported_and_the_php_pack_silences_it() {
	php_pack_family(LARAVEL, "Laravel");
}

#[test]
fn a_published_wordpress_site_is_reported_and_the_php_pack_silences_it() {
	php_pack_family(WORDPRESS, "WordPress");
}

#[test]
fn a_published_php_app_is_reported_and_the_php_pack_silences_it() {
	php_pack_family(PHP, "PHP");
}

#[test]
fn the_official_wordpress_image_is_recognised_without_a_build() {
	let dir = tempfile::tempdir().unwrap();
	let found = reported(&image_app("wordpress:6"), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].starts_with("serves WordPress"), "{}", found[0]);
	assert!(reported(&image_app("example/wordpress-backup:1"), dir.path()).is_empty());
}

#[test]
fn laravel_is_recognised_before_django_when_both_are_present() {
	let dir = project(&[
		("artisan", "#!/usr/bin/env php\n"),
		(
			"composer.json",
			r#"{"require":{"laravel/framework":"^11.0"}}"#,
		),
		("manage.py", "os.environ['DJANGO_SETTINGS_MODULE'] = 'x'\n"),
	]);
	let found = reported(&app(true, NO_FILTER), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].starts_with("serves Laravel"), "{}", found[0]);
}

#[test]
fn a_next_js_context_is_not_read_by_this_check() {
	let dir = project(&[
		(
			"package.json",
			r#"{"name":"shop","dependencies":{"next":"14.2.3"}}"#,
		),
		("index.php", "<?php\n"),
	]);
	assert!(reported(&app(true, NO_FILTER), dir.path()).is_empty());
}

/// Runs `reported` on a thread and fails when it has not returned in 10 seconds:
/// the failure under test is a read of a FIFO that never ends.
#[cfg(unix)]
fn reported_within_budget(yaml: String, dir: PathBuf) -> Vec<String> {
	let (tx, rx) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		let _ = tx.send(reported(&yaml, &dir));
	});
	rx.recv_timeout(std::time::Duration::from_secs(10))
		.expect("the check did not return within 10 seconds")
}

/// Makes a FIFO at `path` with the `mkfifo` tool; the binary forbids `unsafe`.
#[cfg(unix)]
fn make_fifo(path: &Path) {
	let status = std::process::Command::new("mkfifo")
		.arg(path)
		.status()
		.expect("mkfifo");
	assert!(status.success(), "mkfifo failed");
}

#[cfg(unix)]
#[test]
fn a_manage_py_that_is_a_fifo_gives_nothing_without_blocking() {
	let dir = tempfile::tempdir().unwrap();
	make_fifo(&dir.path().join("manage.py"));
	let found = reported_within_budget(app(true, NO_FILTER), dir.path().to_path_buf());
	assert!(found.is_empty(), "{found:?}");
}

#[test]
fn an_oversized_manage_py_gives_nothing() {
	let dir = tempfile::tempdir().unwrap();
	let head = "os.environ['DJANGO_SETTINGS_MODULE'] = 'x'\n";
	let padding = "#".repeat(256 * 1024);
	fs::write(dir.path().join("manage.py"), format!("{head}{padding}")).unwrap();
	assert!(reported(&app(true, NO_FILTER), dir.path()).is_empty());
}

#[test]
fn the_wordpress_image_with_a_docker_hub_host_is_recognised_and_a_lookalike_is_not() {
	let dir = tempfile::tempdir().unwrap();
	for image in [
		"docker.io/wordpress:6",
		"index.docker.io/wordpress:6",
		"docker.io/library/wordpress:6",
	] {
		let found = reported(&image_app(image), dir.path());
		assert_eq!(found.len(), 1, "{image}: {found:?}");
		assert!(found[0].starts_with("serves WordPress"), "{}", found[0]);
	}
	for lookalike in ["ghcr.io/someone/wordpress:6", "example/wordpress-backup:1"] {
		assert!(
			reported(&image_app(lookalike), dir.path()).is_empty(),
			"{lookalike} must not match"
		);
	}
}

#[test]
fn each_spelling_of_the_official_wordpress_image_is_recognised() {
	let dir = tempfile::tempdir().unwrap();
	let digest = format!("wordpress@sha256:{}", "0".repeat(64));
	for image in [
		"wordpress:6",
		"library/wordpress:6",
		"docker.io/wordpress:6",
		"docker.io/library/wordpress:6",
		"index.docker.io/wordpress:6",
		"index.docker.io/library/wordpress:6",
		digest.as_str(),
	] {
		let found = reported(&image_app(image), dir.path());
		assert_eq!(found.len(), 1, "{image}: {found:?}");
		assert!(found[0].starts_with("serves WordPress"), "{}", found[0]);
	}
}

#[test]
fn a_repository_that_only_ends_in_wordpress_is_not_the_official_image() {
	let dir = tempfile::tempdir().unwrap();
	for lookalike in [
		"ghcr.io/library/wordpress:6",
		"quay.io/library/wordpress:6",
		"docker.io/someone/wordpress:6",
		"library/wordpress-nginx:6",
		"mywordpress:6",
	] {
		assert!(
			reported(&image_app(lookalike), dir.path()).is_empty(),
			"{lookalike} must not match"
		);
	}
}

#[test]
fn a_laravel_app_with_the_nextjs_pack_is_still_reported() {
	let dir = project(LARAVEL);
	let nextjs = format!(
		"    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 8080\n      publish: \"127.0.0.1:8080\"\n      pack: {{name: nextjs, version: \"1.1.0\", digest: \"{PHP_DIGEST}\"}}\n"
	);
	let found = reported(&app(false, &nextjs), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].starts_with("serves Laravel"), "{}", found[0]);
}

#[test]
fn a_manage_py_that_names_the_settings_only_in_a_comment_is_still_django() {
	let dir = project(&[(
		"manage.py",
		"# os.environ['DJANGO_SETTINGS_MODULE'] is set elsewhere\n",
	)]);
	let found = reported(&app(true, NO_FILTER), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].starts_with("serves Django"), "{}", found[0]);
}

#[test]
fn a_published_symfony_app_is_php_and_not_laravel() {
	let dir = project(&[
		("artisan", "#!/usr/bin/env php\n"),
		("composer.json", r#"{"require":{"symfony/symfony":"^7.0"}}"#),
		("index.php", "<?php\n"),
	]);
	let found = reported(&app(true, NO_FILTER), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].starts_with("serves PHP"), "{}", found[0]);
	assert!(!found[0].contains("Laravel"), "{}", found[0]);
}

#[test]
fn a_published_wordpress_build_with_only_wp_includes_is_reported() {
	let dir = tempfile::tempdir().unwrap();
	fs::create_dir_all(dir.path().join("wp-includes")).unwrap();
	fs::write(dir.path().join("wp-includes/version.php"), "<?php\n").unwrap();
	let found = reported(&app(true, NO_FILTER), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].contains("serves WordPress"), "{}", found[0]);
}

#[test]
fn a_wordpress_image_with_a_build_folder_is_wordpress_and_not_php() {
	let dir = project(PHP);
	let yaml =
		"services:\n  web:\n    image: wordpress:6\n    build: .\n    ports: [\"8080:8080\"]\n";
	let found = reported(yaml, dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].contains("serves WordPress"), "{}", found[0]);
	assert!(!found[0].contains("serves PHP"), "{}", found[0]);
}

#[test]
fn an_exposed_php_app_with_no_published_port_gives_nothing() {
	let dir = project(PHP);
	let yaml = "services:\n  web:\n    build: .\n    expose: [\"8080\"]\n";
	assert!(reported(yaml, dir.path()).is_empty());
}

#[test]
fn a_public_index_php_alone_is_recognised_as_php() {
	let dir = tempfile::tempdir().unwrap();
	fs::create_dir_all(dir.path().join("public")).unwrap();
	fs::write(dir.path().join("public/index.php"), "<?php\n").unwrap();
	let found = reported(&app(true, NO_FILTER), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].starts_with("serves PHP"), "{}", found[0]);
}

#[test]
fn an_empty_composer_json_alone_is_recognised_as_php() {
	let dir = project(&[("composer.json", "{}")]);
	let found = reported(&app(true, NO_FILTER), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].starts_with("serves PHP"), "{}", found[0]);
}

#[test]
fn the_wordpress_image_with_the_php_pack_gives_nothing() {
	let dir = tempfile::tempdir().unwrap();
	let yaml = format!(
		"services:\n  web:\n    image: wordpress:6\n    ports: [\"8080:8080\"]\n{}",
		php_pack()
	);
	assert!(reported(&yaml, dir.path()).is_empty());
}

#[test]
fn a_published_wordpress_build_with_only_wp_login_is_reported_without_a_filter() {
	let dir = project(&[("wp-login.php", "<?php\n")]);
	let found = reported(&app(true, NO_FILTER), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].starts_with("serves WordPress"), "{}", found[0]);
}

#[test]
fn an_index_php_directory_alone_gives_nothing() {
	let dir = tempfile::tempdir().unwrap();
	fs::create_dir_all(dir.path().join("index.php")).unwrap();
	assert!(reported(&app(true, NO_FILTER), dir.path()).is_empty());
}

#[test]
fn a_laravel_composer_json_without_artisan_is_php_and_not_laravel() {
	let dir = project(&[(
		"composer.json",
		r#"{"require":{"laravel/framework":"^11.0"}}"#,
	)]);
	let found = reported(&app(true, NO_FILTER), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].starts_with("serves PHP"), "{}", found[0]);
	assert!(!found[0].contains("Laravel"), "{}", found[0]);
}

#[test]
fn a_php_app_with_the_nextjs_pack_is_still_reported_as_php() {
	let dir = project(PHP);
	let nextjs = format!(
		"    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 8080\n      publish: \"127.0.0.1:8080\"\n      pack: {{name: nextjs, version: \"1.1.0\", digest: \"{PHP_DIGEST}\"}}\n"
	);
	let found = reported(&app(true, &nextjs), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].starts_with("serves PHP"), "{}", found[0]);
}

#[test]
fn a_django_app_with_an_index_php_behind_the_baseline_ingress_gives_nothing() {
	let dir = project(&[DJANGO[0], ("index.php", "<?php\n")]);
	assert!(reported(&app(true, BASELINE), dir.path()).is_empty());
}

#[test]
fn the_official_wordpress_image_pinned_by_digest_is_recognised_without_a_build() {
	let dir = tempfile::tempdir().unwrap();
	let image = format!("wordpress:6.4@sha256:{}", "0".repeat(64));
	let found = reported(&image_app(&image), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].starts_with("serves WordPress"), "{}", found[0]);
}
