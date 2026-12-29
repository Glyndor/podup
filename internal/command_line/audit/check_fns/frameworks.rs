//! A web application that serves Django, Laravel, WordPress or plain PHP on a
//! published port with no ingress filter in front of it. Informational: it is
//! reported as Low and never as a failure, because the application may sit
//! behind something the file does not show.
//! Recognised from the compose file and the build folder only; the official
//! WordPress image is matched by its repository. Nothing is run.

use std::path::Path;

use podup::compose::types::{PackChoice, Service};

use super::super::HostContext;
use super::package_json::{holds, lists_dependency, lists_in};
use super::telemetry::repository;
use super::{finding, Finding};

const CHECK: &str = "framework_without_ingress_filter";

/// The products the check names.
#[derive(Clone, Copy)]
enum Product {
	WordPress,
	Laravel,
	Django,
	Php,
}

impl Product {
	/// The name the reason gives the product.
	fn name(self) -> &'static str {
		match self {
			Self::WordPress => "WordPress",
			Self::Laravel => "Laravel",
			Self::Django => "Django",
			Self::Php => "PHP",
		}
	}
}

/// Whether `dir/file` is a regular file. Only its metadata is read, so a FIFO
/// is never opened.
fn is_file(dir: &Path, file: &str) -> bool {
	std::fs::metadata(dir.join(file)).is_ok_and(|meta| meta.is_file())
}

/// Whether the image reference is the official WordPress image: its repository,
/// without tag or digest, is `wordpress` or `library/wordpress`, with or
/// without the Docker Hub host (`docker.io/` or `index.docker.io/`) in front.
/// Any other registry or namespace is a different image.
fn is_wordpress_image(reference: &str) -> bool {
	matches!(
		repository(reference).as_str(),
		"wordpress"
			| "library/wordpress"
			| "docker.io/wordpress"
			| "docker.io/library/wordpress"
			| "index.docker.io/wordpress"
			| "index.docker.io/library/wordpress"
	)
}

/// Whether the build context holds a file that only a WordPress site has.
fn has_wordpress_file(dir: &Path) -> bool {
	["wp-config.php", "wp-login.php", "wp-includes/version.php"]
		.iter()
		.any(|file| is_file(dir, file))
}

/// The product the service serves, or `None`. A context whose `package.json`
/// lists Next.js belongs to the Next.js check and is not read here. Django is
/// recognised by the bytes `DJANGO_SETTINGS_MODULE` in `manage.py`: the file is
/// searched as text and is not parsed as Python, so a mention in a comment counts.
fn recognise(service: &Service, dir: Option<&Path>) -> Option<Product> {
	if dir.is_some_and(|dir| lists_dependency(dir, "next")) {
		return None;
	}
	if service.image.as_deref().is_some_and(is_wordpress_image)
		|| dir.is_some_and(has_wordpress_file)
	{
		return Some(Product::WordPress);
	}
	let dir = dir?;
	if is_file(dir, "artisan") && lists_in(dir, "composer.json", "require", "laravel/framework") {
		return Some(Product::Laravel);
	}
	if holds(dir, "manage.py", "DJANGO_SETTINGS_MODULE") {
		return Some(Product::Django);
	}
	if ["composer.json", "index.php", "public/index.php"]
		.iter()
		.any(|file| is_file(dir, file))
	{
		return Some(Product::Php);
	}
	None
}

/// Whether the service selects the `php` pack of the ingress filter.
fn declares_php(service: &Service) -> bool {
	matches!(
		service.ingress.as_ref().and_then(|spec| spec.pack.as_ref()),
		Some(PackChoice::Named(pack)) if pack.name == "php"
	)
}

/// The reason for a product that is served without a filter.
fn reason(product: Product) -> String {
	match product {
		Product::Django => "serves Django on a published port with no ingress filter: a filter in front of it is one `x-podup-ingress` on this service, with `policy: ./ingress.policy`, \
			`port:` the port the app listens on and `publish: \"127.0.0.1:<host port>\"`; the baseline rules apply by themselves, and docs/ingress-frameworks.md lists optional rules for the admin and the debug pages".to_string(),
		other => format!(
			"serves {} on a published port with no ingress filter of the php pack: a filter in front of it is one `x-podup-ingress` on this service, with `policy: ./ingress.policy`, \
			`port:` the port the web server listens on, `publish: \"127.0.0.1:<host port>\"`, and \
			`pack: {{name: php, version: \"1.1.0\", digest: <the digest in docs/ingress-php.md>}}`; docs/ingress-frameworks.md lists optional rules and what the filter does not do",
			other.name()
		),
	}
}

/// Finds a web application published on the host that serves Django, Laravel,
/// WordPress or PHP with no ingress filter in front of it.
pub fn check_framework_without_ingress_filter(name: &str, host: &HostContext<'_>) -> Vec<Finding> {
	let service = host.written;
	if service.ports.is_empty() && service.ingress.is_none() {
		return Vec::new();
	}
	let dir = service
		.build
		.as_ref()
		.map(|build| host.base_dir.join(build.context()));
	let Some(product) = recognise(service, dir.as_deref()) else {
		return Vec::new();
	};
	let filtered = match product {
		Product::Django => service.ingress.is_some(),
		_ => declares_php(service),
	};
	if filtered {
		return Vec::new();
	}
	vec![finding(name, CHECK, &reason(product))]
}

#[cfg(test)]
#[path = "tests/frameworks_tests.rs"]
mod tests;
