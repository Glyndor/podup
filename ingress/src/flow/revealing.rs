//! The headers that name the software behind an answer, and the version of it. The filter removes them from every
//! answer it relays, the final one, a switch of protocols and the answers it writes itself. The list is fixed: no
//! policy line, `except` or setting turns it off. An `except` line that names one of these headers is refused as an
//! unknown rule, because a header is not a rule.
//!
//! The list holds only headers that no client needs. `Via`, `X-Request-Id` and `X-Pingback` are read by proxies and
//! clients, and the `X-Nextjs-*` headers are read by the Next.js router, which is why none of them is here. Removing
//! these headers hides the software; it does not fix a weakness in it, so keeping the software up to date still
//! matters.

use crate::header::header_key;

/// The names removed from every answer, in the form `header_key` gives them.
const NAMES: [&str; 10] = [
	// Apache, nginx, IIS and most other servers: the server software and its version.
	"server",
	// Express, PHP with `expose_php`, ASP.NET and Next.js.
	"x-powered-by",
	// ASP.NET Web Forms.
	"x-aspnet-version",
	// ASP.NET MVC.
	"x-aspnetmvc-version",
	// Drupal and other content systems that name themselves.
	"x-generator",
	// Ruby on Rails, with the time the request took.
	"x-runtime",
	// Bitrix Site Manager.
	"x-powered-cms",
	// WordPress, on a redirect it sends.
	"x-redirect-by",
	// Drupal, on a page served from its page cache.
	"x-drupal-cache",
	// Drupal, on a page served from its dynamic page cache.
	"x-drupal-dynamic-cache",
];

/// The prefixes of the names removed from every answer. Every header the LiteSpeed server and its cache plugins send
/// starts with `X-LiteSpeed-`.
const PREFIXES: [&str; 1] = ["x-litespeed-"];

/// Whether the header `name` names the software behind an answer, and so is removed from it. The name is compared
/// without regard to case, and `_` counts as `-`.
pub(crate) fn reveals(name: &str) -> bool {
	let key = header_key(name);
	NAMES.contains(&key.as_str()) || PREFIXES.iter().any(|prefix| key.starts_with(prefix))
}

#[cfg(test)]
#[path = "revealing_tests.rs"]
mod tests;
