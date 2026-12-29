//! The PHP pack of the ingress filter on a real engine: a real nginx hands the
//! PHP paths to a real PHP-FPM, and the filter stands in front of nginx. The
//! filter refuses each attack before the server sees it, and the same server
//! without the filter runs the script, so the refusal is the filter's doing.
//!
//! The tests need the published podup-ingress image and a Podman they can reach.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::harness::{free_port, podman, run, run_ok, DownGuard, USERNS};

/// The digest of the php pack's rules file, as the pack page writes it.
const PHP_DIGEST: &str = "sha256:5c027c2e032433d0201f271f45c6804a1a53754779948f8280b8d5e5dd434c27";

/// The same images and pins as the PHP guide's fixture.
const NGINX: &str = "docker.io/nginxinc/nginx-unprivileged:stable-alpine@sha256:f5116ed4606f3eb015dd4a8e28cb9b351476dc0ad4bc6e9f93b19cec130cdf03";
const FPM: &str = "docker.io/library/php:8.5-fpm-alpine@sha256:5773ad51c021843cfb14c27c52b65ac090eb246ff49e46431379dee1b4cefe9c";

/// The policy the operator wrote: the service answers to one host.
const POLICY: &str = "podup-ingress 1\npublic-host www.example.com\n";

const INDEX_MARKER: &str = "index-ran-7f3a";
const EVIL_MARKER: &str = "evil-ran-7f3a";
const JPG_BODY: &str = "jpg-body-7f3a";
const EVIL_FILE: &str = "/tmp/evil-created";

/// Requests the filter must refuse before any byte reaches nginx, with the
/// status the filter answers. A control byte is malformed, so it is a 400.
const REFUSED: [(&str, &str); 9] = [
	("/uploads/evil.php", "403"),
	("/uploads/evil.PHP", "403"),
	("/uploads/a.jpg/x.php", "403"),
	("/index.php/extra", "403"),
	("/index.php%0a", "403"),
	("/index.php%0A", "403"),
	("/uploads/%2e%2e/uploads/evil.php", "403"),
	("/uploads%2Fevil.php", "403"),
	("/uploads/evil.php%00.jpg", "400"),
];

/// The server's configuration. It is naive on purpose: every `.php` path is
/// handed to FastCGI, so the filter is the only thing that can refuse one.
const NGINX_CONF: &str = "worker_processes 1;
pid /tmp/nginx.pid;
error_log /dev/stderr notice;
events {
    worker_connections 64;
}
http {
    access_log /dev/stdout;
    client_body_temp_path /tmp/client_temp;
    proxy_temp_path /tmp/proxy_temp;
    fastcgi_temp_path /tmp/fastcgi_temp;
    uwsgi_temp_path /tmp/uwsgi_temp;
    scgi_temp_path /tmp/scgi_temp;
    server {
        listen 8080;
        server_name _;
        root /var/www/html;
        location = / {
            rewrite ^ /index.php last;
        }
        location ~ \\.php(/|$) {
            fastcgi_split_path_info ^(.+?\\.php)(/.*)$;
            include fastcgi_params;
            fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;
            fastcgi_param PATH_INFO $fastcgi_path_info;
            fastcgi_pass fpm:9000;
        }
        location / {
            try_files $uri =404;
        }
    }
}
";

/// The project with the filter in front of the server. The server and PHP-FPM
/// share a network with no route out, and only the filter publishes.
fn filtered(publish: u16) -> String {
	// On a host where SELinux enforces, a container cannot read a bind mount without
	// the `z` relabel; where SELinux is off the option does nothing.
	format!(
		"services:\n  web:\n    image: {NGINX}\n    init: true\n    user: \"82:82\"\n    \
		 cap_drop: [ALL]\n    security_opt: [\"no-new-privileges:true\"]\n    networks: \
		 [backend]\n    volumes:\n      - ./nginx.conf:/etc/nginx/nginx.conf:ro,z\n      - \
		 ./public:/var/www/html:ro,z\n    tmpfs:\n      - /tmp:rw,noexec,nosuid,nodev,size=16m,mode=1777\n    \
		 x-podup-ingress:\n      policy: ./ingress.policy\n      port: 8080\n      publish: \
		 \"127.0.0.1:{publish}\"\n      pack:\n        name: php\n        version: \"1.0.0\"\n        \
		 digest: \"{PHP_DIGEST}\"\n{fpm}networks:\n  backend:\n    internal: true\n",
		fpm = fpm_service(),
	)
}

/// The same project with the server published on the loopback and no filter.
fn direct(publish: u16) -> String {
	format!(
		"services:\n  web:\n    image: {NGINX}\n    init: true\n    user: \"82:82\"\n    \
		 cap_drop: [ALL]\n    security_opt: [\"no-new-privileges:true\"]\n    networks: \
		 [edge, backend]\n    ports:\n      - \"127.0.0.1:{publish}:8080\"\n    volumes:\n      - \
		 ./nginx.conf:/etc/nginx/nginx.conf:ro,z\n      - ./public:/var/www/html:ro,z\n    tmpfs:\n      \
		 - /tmp:rw,noexec,nosuid,nodev,size=16m,mode=1777\n{fpm}networks:\n  edge: {{}}\n  \
		 backend:\n    internal: true\n",
		fpm = fpm_service(),
	)
}

/// PHP-FPM on the internal network, with no published port.
fn fpm_service() -> String {
	format!(
		"  fpm:\n    image: {FPM}\n    init: true\n    user: \"82:82\"\n    cap_drop: [ALL]\n    \
		 security_opt: [\"no-new-privileges:true\"]\n    networks: [backend]\n    volumes:\n      - \
		 ./public:/var/www/html:ro,z\n    tmpfs:\n      - /tmp:rw,noexec,nosuid,nodev,size=32m,mode=1777,uid=82,gid=82\n"
	)
}

/// The site the test serves: a front controller, an upload that is a script,
/// and an upload that is data.
fn write_site(dir: &Path) {
	std::fs::create_dir_all(dir.join("public/uploads")).expect("the site folder");
	std::fs::write(
		dir.join("public/index.php"),
		format!("<?php echo '{INDEX_MARKER}';\n"),
	)
	.expect("index.php is written");
	std::fs::write(
		dir.join("public/uploads/evil.php"),
		format!("<?php\nfile_put_contents('{EVIL_FILE}', 'x');\necho '{EVIL_MARKER}';\n"),
	)
	.expect("evil.php is written");
	std::fs::write(dir.join("public/uploads/a.jpg"), JPG_BODY).expect("a.jpg is written");
	std::fs::write(dir.join("nginx.conf"), NGINX_CONF).expect("nginx.conf is written");
}

/// A `GET` of the path, read whole, or `None` when the port does not answer.
fn try_get(port: u16, path: &str) -> Option<String> {
	let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
	stream
		.set_read_timeout(Some(Duration::from_secs(20)))
		.ok()?;
	stream
		.write_all(
			format!("GET {path} HTTP/1.1\r\nHost: www.example.com\r\nConnection: close\r\n\r\n")
				.as_bytes(),
		)
		.ok()?;
	let mut answer = String::new();
	stream.read_to_string(&mut answer).ok()?;
	Some(answer)
}

/// A `GET` of the path, read whole.
fn get(port: u16, path: &str) -> String {
	try_get(port, path).unwrap_or_else(|| panic!("{path} is not answered"))
}

/// Polls the path until it answers 200, so the test does not race the start.
fn wait_for_200(port: u16, path: &str) -> String {
	let deadline = Instant::now() + Duration::from_secs(120);
	loop {
		let answer = try_get(port, path).unwrap_or_default();
		if status(&answer).contains("200") {
			return answer;
		}
		assert!(Instant::now() < deadline, "{path} is not served: {answer}");
		std::thread::sleep(Duration::from_millis(500));
	}
}

/// The first line of an answer.
fn status(answer: &str) -> String {
	answer.lines().next().unwrap_or_default().to_string()
}

/// The access log of one service of the project.
fn logs_of(compose_path: &str, name: &str, service: &str) -> String {
	let out = run(&["-f", compose_path, "-p", name, "logs", service]);
	String::from_utf8_lossy(&out.stdout).to_string()
}

/// Asserts that PHP-FPM is running and the script the filter refused was not
/// created there.
fn assert_no_evil_file(compose_path: &str, name: &str) {
	let out = run(&[
		"-f",
		compose_path,
		"-p",
		name,
		"exec",
		"-T",
		"fpm",
		"sh",
		"-c",
		&format!("test -d /var/www/html && test ! -e {EVIL_FILE}"),
	]);
	assert!(
		out.status.success(),
		"the script was created or PHP-FPM is not reachable: {}",
		String::from_utf8_lossy(&out.stderr)
	);
}

#[tokio::test]
async fn the_filter_refuses_each_attack_before_the_server_and_the_control_passes() {
	if podman().await.is_none() {
		return;
	}
	let _userns = USERNS.lock().await;
	let publish = free_port();
	let guard = DownGuard::new("php-live", &filtered(publish));
	let compose_path = guard.compose_path().to_string();
	let name = guard.name().to_string();
	write_site(&guard.dir());
	std::fs::write(guard.dir().join("ingress.policy"), POLICY).expect("the policy is written");

	let out = run_ok(&["-f", &compose_path, "-p", &name, "up", "--wait"]);
	assert!(
		out.status.success(),
		"{}",
		String::from_utf8_lossy(&out.stderr)
	);

	// The chain works: the front controller and a plain upload are served.
	let index = wait_for_200(publish, "/");
	assert!(index.contains(INDEX_MARKER), "{index}");
	let jpg = get(publish, "/uploads/a.jpg");
	assert!(status(&jpg).contains("200"), "{jpg}");
	assert!(jpg.contains(JPG_BODY), "{jpg}");

	// Each attack is refused, and the script it names never runs.
	for (path, code) in REFUSED {
		let answer = get(publish, path);
		assert!(status(&answer).contains(code), "{path}: {answer}");
		assert!(!answer.contains(EVIL_MARKER), "{path}: {answer}");
	}
	assert_no_evil_file(&compose_path, &name);

	// Nothing reached the server: its access log has the control requests and
	// neither a refused path nor the script's name.
	let logs = logs_of(&compose_path, &name, "web");
	assert!(logs.contains("GET / HTTP/"), "{logs}");
	assert!(logs.contains("GET /uploads/a.jpg HTTP/"), "{logs}");
	assert!(!logs.contains("evil"), "{logs}");
	assert!(!logs.contains("index.php"), "{logs}");
	for (path, _) in REFUSED {
		assert!(
			!logs.contains(&format!("GET {path} HTTP/")),
			"{path}: {logs}"
		);
	}
}

#[tokio::test]
async fn without_the_filter_the_same_server_runs_the_script_the_filter_refused() {
	if podman().await.is_none() {
		return;
	}
	let _userns = USERNS.lock().await;
	let publish = free_port();
	let guard = DownGuard::new("php-live-direct", &direct(publish));
	let compose_path = guard.compose_path().to_string();
	let name = guard.name().to_string();
	write_site(&guard.dir());

	let out = run_ok(&["-f", &compose_path, "-p", &name, "up", "--wait"]);
	assert!(
		out.status.success(),
		"{}",
		String::from_utf8_lossy(&out.stderr)
	);

	// The same server, with no filter, runs the script that the filter refused.
	let index = wait_for_200(publish, "/");
	assert!(index.contains(INDEX_MARKER), "{index}");
	let evil = get(publish, "/uploads/evil.php");
	assert!(status(&evil).contains("200"), "{evil}");
	assert!(evil.contains(EVIL_MARKER), "{evil}");
	let out = run(&[
		"-f",
		&compose_path,
		"-p",
		&name,
		"exec",
		"-T",
		"fpm",
		"sh",
		"-c",
		&format!("test -e {EVIL_FILE}"),
	]);
	assert!(
		out.status.success(),
		"the script did not create its file: {}",
		String::from_utf8_lossy(&out.stderr)
	);
}
