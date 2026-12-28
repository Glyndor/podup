//! The PHP pack against the running program: each rule in force refuses the request it names, and each optional rule
//! refuses its request with its example values. A refused request reaches no upstream. Every rule has a control request
//! near it that passes. The baseline and the pack are read through `packs::find`, and the optional file through
//! `include_str!`, so the file and the cases cannot drift apart.
//!
//! The program reads one file, so the sets of the pack are written as the generator writes them: a set the operator
//! gives replaces the pack's set of the same name, so the pack's line for that set is left out of the file.

mod support;

use support::{baseline_rules, status, Filter, Upstream, OK};

/// The optional file of the pack, which holds the rules an operator may copy.
const OPTIONAL: &str = include_str!("../packs/php/1.0.0/optional.policy");

/// A request, the status it gets and the rule that refuses it; an empty rule means it reaches the upstream.
type Case = (String, u16, &'static str);

/// A GET request for `path` on the public host.
fn get(path: &str) -> String {
	format!("GET {path} HTTP/1.1\r\nHost: www.example.com\r\n\r\n")
}

/// A request that reaches the upstream.
fn passes(path: &str) -> Case {
	(get(path), 200, "")
}

/// A request that is refused by `rule`.
fn refused(path: &str, rule: &'static str) -> Case {
	(get(path), 403, rule)
}

/// The rules of the PHP pack without its header line.
fn php_rules() -> String {
	php_rules_of("1.0.0")
}

/// The rules of the PHP pack of `version` without its header line.
fn php_rules_of(version: &str) -> String {
	let pack = podup_ingress::packs::find("php", version).expect("the PHP pack is shipped");
	let mut lines = pack.rules.lines();
	let _ = lines.next();
	lines.collect::<Vec<&str>>().join("\n") + "\n"
}

/// The rules in force: the baseline and the PHP pack, written into one file.
fn in_force() -> String {
	baseline_rules() + &php_rules()
}

/// The rules in force without the pack's line for each set in `names`: the operator gives those sets in its own file.
fn in_force_replacing(names: &[&str]) -> String {
	let kept: Vec<String> = php_rules()
		.lines()
		.filter(|line| {
			!names
				.iter()
				.any(|name| line.starts_with(&format!("set {name} ")))
		})
		.map(str::to_string)
		.collect();
	baseline_rules() + &(kept.join("\n") + "\n")
}

/// The one deny line of the optional file that names `id`, as the file writes it.
fn optional_line(id: &str) -> String {
	let found = OPTIONAL
		.lines()
		.find(|line| line.starts_with("deny ") && line.split_ascii_whitespace().nth(1) == Some(id));
	format!("{}\n", found.expect("the optional file holds the rule"))
}

/// Starts the program with `file` as its policy and checks each case: its status, the rule the log names, and that a
/// refused request reaches no upstream.
fn check_file(file: &str, cases: &[Case]) {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, file);
	for (request, want, rule) in cases {
		let bytes = upstream.received().len();
		let connections = upstream.connections();
		let got = filter.send(request.as_bytes());
		assert_eq!(status(&got), *want, "{request:?}");
		if rule.is_empty() {
			assert!(upstream.received().len() > bytes, "{request:?}");
		} else {
			assert_eq!(upstream.connections(), connections, "{request:?}");
			let line = filter.line("\"event\":\"refused\"");
			let named = format!("\"rule\":\"{rule}\",\"status\":{want},");
			assert!(line.contains(&named), "{request:?}: {line}");
			assert_eq!(
				upstream.received().len(),
				bytes,
				"{request:?}: no byte of a refused request reaches the upstream"
			);
		}
	}
}

/// Checks the cases against the rules in force with `extra` written after them.
fn check(extra: &str, cases: &[Case]) {
	check_file(&(in_force() + extra), cases);
}

/// One row per rule of the pack: the rule, an attack it refuses, a control it lets through, and the status and rule the
/// attack gets once only that rule is excepted. An empty rule there means the attack is served. A PHP file under the
/// uploads folder is also an entry-rule refusal, so excepting the upload rule alone leaves it refused by the entry rule.
const ROWS: [(&str, &str, &str, &str); 4] = [
	("php.entry", "/admin.php", "/index.php", ""),
	(
		"php.upload-script",
		"/uploads/a.php",
		"/uploads/a.jpg",
		"php.entry",
	),
	("php.manifests", "/composer.lock", "/about", ""),
	("php.server-config", "/.htaccess", "/about", ""),
];

#[test]
fn every_rule_of_the_pack_refuses_its_attack_passes_its_control_and_is_the_one_refusing() {
	for (rule, attack, control, by_other) in ROWS {
		check("", &[refused(attack, rule), passes(control)]);
		let excepted = if by_other.is_empty() {
			passes(attack)
		} else {
			refused(attack, by_other)
		};
		check(&format!("except {rule} test\n"), &[excepted]);
	}
}

#[test]
fn the_entry_rule_refuses_an_upper_or_mixed_case_script_path() {
	check(
		"",
		&[
			passes("/index.php"),
			refused("/INDEX.PHP", "php.entry"),
			refused("/Index.Php", "php.entry"),
			refused("/index.PhAr", "php.entry"),
			refused("/Admin.PHTML", "php.entry"),
		],
	);
}

#[test]
fn the_upload_rule_refuses_an_upper_or_mixed_case_script_under_the_uploads() {
	check(
		"",
		&[
			passes("/uploads/a.jpg"),
			refused("/uploads/A.PHP", "php.upload-script"),
			refused("/uploads/a.Phar", "php.upload-script"),
			refused("/uploads/x.PhTmL", "php.upload-script"),
		],
	);
}

#[test]
fn the_double_encoded_dot_of_a_script_is_refused_by_the_baseline() {
	check(
		"",
		&[
			passes("/index.php"),
			refused("/index%252ephp", "base.double-encoding"),
			refused("/uploads/a%252ephp", "base.double-encoding"),
			refused("/%252e%252e/uploads/a.php", "base.double-encoding"),
		],
	);
}

#[test]
fn an_encoded_separator_cannot_hide_a_script_under_the_uploads() {
	check(
		"",
		&[
			passes("/uploads/a.jpg"),
			refused("/uploads%2Fa.php", "base.encoded-separator"),
			refused("/uploads%2fa.php", "base.encoded-separator"),
		],
	);
}

#[test]
fn the_path_info_after_an_entry_point_is_refused_as_a_script() {
	check(
		"",
		&[
			passes("/index.php?a=/extra"),
			refused("/index.php/extra", "php.entry"),
			refused("/index.php/extra.php", "php.entry"),
			refused("/index.php/uploads/a.jpg", "php.entry"),
		],
	);
}

#[test]
fn the_entry_rule_refuses_a_script_that_is_not_an_entry_point() {
	check(
		"",
		&[
			passes("/index.php"),
			passes("/index.php?a=1"),
			refused("/INDEX.php", "php.entry"),
			refused("/admin.php", "php.entry"),
			refused("/index.php/x", "php.entry"),
			refused("/index.php/x.php", "php.entry"),
			refused("/index.php;foo", "php.entry"),
			refused("/secret.php%3f", "php.entry"),
			refused("/secret.php%23", "php.entry"),
			refused("/x.phtml%3f", "php.entry"),
			refused("/index.php%3f", "php.entry"),
			refused(
				"/vendor/phpunit/phpunit/src/Util/PHP/eval-stdin.php",
				"php.entry",
			),
		],
	);
}

#[test]
fn the_baseline_refuses_the_encoded_forms_of_a_script_before_the_pack() {
	check(
		"",
		&[
			refused("/index.php%0a", "base.encoded-control"),
			refused("/index.php%0A", "base.encoded-control"),
			refused("/index%252ephp", "base.double-encoding"),
			refused("/a/../admin.php", "base.dot-segment"),
			refused("/a%2Fadmin.php", "base.encoded-separator"),
		],
	);
}

#[test]
fn the_paths_that_only_contain_php_pass() {
	check(
		"",
		&[
			passes("/"),
			passes("/about"),
			passes("/uploads/a.jpg"),
			passes("/uploads/a.php.jpg"),
			passes("/phpinfo"),
			passes("/assets/app.js"),
		],
	);
}

#[test]
fn the_upload_rule_refuses_a_script_under_the_folder_of_the_uploads() {
	check(
		"",
		&[
			refused("/uploads/a.php", "php.upload-script"),
			refused("/uploads/a.PHTML", "php.upload-script"),
			refused("/uploads/a.php.jpg/x.phtml", "php.upload-script"),
			refused("/uploads/a.php%20", "base.trailing"),
			refused("/uploads/x.php%3f", "php.upload-script"),
		],
	);
}

#[test]
fn the_manifests_rule_refuses_a_manifest_served_as_a_file() {
	check(
		"",
		&[
			refused("/composer.lock", "php.manifests"),
			refused("/composer.json", "php.manifests"),
			refused("/composer.json%3f", "php.manifests"),
			refused("/auth.json", "php.manifests"),
		],
	);
}

#[test]
fn the_server_config_rule_refuses_a_server_configuration_file() {
	check(
		"",
		&[
			refused("/.user.ini", "php.server-config"),
			refused("/.htaccess", "php.server-config"),
			refused("/.htaccess%3f", "php.server-config"),
			refused("/.htpasswd", "php.server-config"),
		],
	);
}

#[test]
fn the_forbidden_rule_refuses_a_path_under_the_set_the_operator_declares() {
	// The pack alone does not refuse the folder: the rule is in force only with the two lines the operator copies.
	check("", &[passes("/private/x")]);
	check(
		&(optional_line("php.forbidden") + "set forbidden /private/\n"),
		&[refused("/private/x", "php.forbidden"), passes("/public/x")],
	);
}

#[test]
fn an_excepted_rule_of_the_pack_leaves_the_policy_and_the_request_is_served() {
	check(
		"except php.manifests test\n",
		&[passes("/composer.lock"), passes("/about")],
	);
}

#[test]
fn an_operators_set_of_scripts_replaces_the_entry_points_of_the_pack() {
	check_file(
		&(in_force_replacing(&["scripts"]) + "set scripts /app.php /admin/index.php\n"),
		&[
			passes("/app.php"),
			passes("/admin/index.php"),
			refused("/index.php", "php.entry"),
		],
	);
}

#[test]
fn an_operators_set_of_uploads_replaces_the_folder_of_the_pack() {
	check_file(
		&(in_force_replacing(&["uploads"]) + "set uploads /media/ /files/\n"),
		&[
			refused("/media/x.php", "php.upload-script"),
			passes("/media/a.jpg"),
		],
	);
}

#[test]
fn an_excepted_entry_rule_lets_its_script_through_and_the_upload_rule_still_holds() {
	check(
		"except php.entry test\n",
		&[
			passes("/admin.php"),
			refused("/uploads/a.php", "php.upload-script"),
		],
	);
}

#[test]
fn the_no_vendor_rule_refuses_a_vendor_folder_when_copied() {
	check("", &[passes("/vendor/x.js")]);
	check(
		&optional_line("php.no-vendor"),
		&[
			refused("/vendor/x.js", "php.no-vendor"),
			passes("/assets/app.js"),
		],
	);
}

#[test]
fn the_upload_script_name_rule_of_1_1_0_refuses_a_script_with_a_suffix_after_it() {
	let rules = baseline_rules() + &php_rules_of("1.1.0");
	check_file(
		&rules,
		&[
			refused("/uploads/evil.php.jpg", "php.upload-script-name"),
			refused("/uploads/evil.PHP.JPG", "php.upload-script-name"),
			refused("/uploads/evil.php5.jpg", "php.upload-script-name"),
			refused("/uploads/evil.php6.jpg", "php.upload-script-name"),
			passes("/uploads/photo.jpg"),
			passes("/uploads/my.photo.jpg"),
			refused("/uploads/evil.php", "php.upload-script"),
			refused("/uploads/evil.php;x.jpg", "php.upload-script"),
		],
	);
}

#[test]
fn the_no_uploads_html_rule_refuses_a_page_upload_when_copied() {
	check("", &[passes("/uploads/a.html")]);
	check(
		&optional_line("php.no-uploads-html"),
		&[
			refused("/uploads/a.html", "php.no-uploads-html"),
			refused("/uploads/a.HTML", "php.no-uploads-html"),
			passes("/uploads/a.jpg"),
		],
	);
}
