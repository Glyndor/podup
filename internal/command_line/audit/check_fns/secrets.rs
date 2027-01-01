use podup::compose::types::{ComposeFile, Service};

use super::{finding, Finding};

/// Field-name segments the `secret_in_environment` check matches after
/// splitting: `PASSWORD`, `SECRET`, `TOKEN`, `KEY`. Comparison is segment
/// equality, case-insensitive (segments are upper-cased before the
/// lookup). Do not rename this back to a substring list: `contains` here
/// reported `MONKEY_HABITAT` and `MD_Keywords` as hard-coded secrets
/// (#1709), and the name is what says which of the two this is.
const SECRET_NAME_SEGMENTS: &[&str] = &["PASSWORD", "SECRET", "TOKEN", "KEY"];

/// Split an environment key into upper-case segments. Splits on the
/// separators `_`, `-`, and `.`, and at camelCase (lower-to-upper) and
/// PascalCase (upper-upper-followed-by-lower) boundaries. The camelCase
/// split is what kept `apiToken` matching under the new rule; without
/// it the helper would have treated `apiToken` as a single segment and
/// the check would have stopped flagging it after the substring match
/// was removed.
pub fn segments(name: &str) -> Vec<String> {
	let mut out = Vec::new();
	for part in name.split(['_', '-', '.']) {
		if part.is_empty() {
			continue;
		}
		// Env keys are conventional identifiers and the keyword list is
		// ASCII; working in bytes keeps the boundary check free of a
		// UTF-8 decode at every step. A non-ASCII byte is upper-cased
		// as-is and never splits on either side.
		let bytes = part.as_bytes();
		let mut start = 0;
		let mut i = 1;
		while i < bytes.len() {
			let prev = bytes[i - 1];
			let cur = bytes[i];
			// Lower-to-upper: `aB`. A non-ASCII lead byte counts as the
			// lower side: before this, `contains` flagged `NKey` spelled
			// with a leading n-tilde, and dropping that would have been a
			// silent false negative rather than the false positive #1709
			// set out to remove. The split index is always an ASCII byte,
			// so it is always a char boundary.
			let lower_upper =
				(prev.is_ascii_lowercase() || !prev.is_ascii()) && cur.is_ascii_uppercase();
			// Upper-upper-followed-by-lower: `ABc` (PascalCase).
			let upper_upper_lower = prev.is_ascii_uppercase()
				&& cur.is_ascii_uppercase()
				&& bytes.get(i + 1).is_some_and(|b| b.is_ascii_lowercase());
			if lower_upper || upper_upper_lower {
				out.push(part[start..i].to_ascii_uppercase());
				start = i;
			}
			i += 1;
		}
		out.push(part[start..].to_ascii_uppercase());
	}
	out
}

/// `environment:` key whose name, split into segments on `_`, `-`, `.`,
/// and camelCase/PascalCase boundaries, has a segment equal to
/// `PASSWORD|SECRET|TOKEN|KEY` (case-insensitive) AND carries a value in
/// compose (literal or interpolated from `${VAR}`). A few keys are
/// exempt. A bare key that inherits from the host is silent. A `_FILE`
/// key whose value has the shape of a path is silent. A key whose name
/// and value show it holds no secret is silent too, as described in
/// `names_no_secret`: a duration, an identifier such as `ACCESS_KEY_ID`,
/// a public value such as `NEXT_PUBLIC_API_KEY`, or the name of one of this
/// service's own `secrets:` entries under a key with no `PASSWORD` segment.
/// A value with the shape of a private credential is never exempt, under any
/// name. A value under an exempt name that has no known credential form is
/// not reported. A key that is not
/// exempt is reported, and so is a URL with a password in it, whatever
/// the key is called.
///
/// The `_FILE` suffix is the documented convention for keeping a secret
/// out of the environment: the value is a path to a file the application
/// reads at runtime. The official Postgres, MariaDB, and MySQL images all
/// spell this `<NAME>_FILE` and point it at a Docker/Kubernetes secrets
/// mount, the canonical one being `/run/secrets/<name>`. The path is not
/// the secret itself, so the key carrying it is not a secret in the
/// environment when the value is path-shaped.
///
/// The exemption is the suffix AND the value's shape, not either alone:
/// the suffix names the convention, the shape is what makes it a path
/// reference. The shape test is the three prefixes an absolute or
/// relative path can take (`/run/secrets/pg`, `./secrets/pg`, `../pg`);
/// a literal password written into a `_FILE` key (`POSTGRES_PASSWORD_FILE:
/// hunter2-real-password`) is still a literal password and the check
/// flags it. Values that merely contain a slash but do not start with one
/// of the three prefixes (`relative/path`, `a/b`) read as plain text, not
/// as a path, and are flagged the same way. Verifying what the path
/// points to (file permissions, mount provenance) is a different audit
/// concern and is out of scope here: the check decides on shape, not on
/// whether the file exists.
///
/// The risk is the same in both value shapes: the value ends up in the
/// container's environment whether it was written literally or injected
/// from the operator's environment through `${VAR}`. A gate whose verdict
/// depends on whether the variable happens to be exported in the caller's
/// shell is not a gate, so both shapes are flagged. A `_FILE` key is
/// judged on the same resolved value: `${VAR}` holding a path stays
/// silent, `${VAR}` holding anything else is flagged, and an unset
/// `${VAR}` resolves to the empty string, which is not a path and is
/// flagged too.
///
/// The verdict is judged on the resolved value, so a name that is exempt
/// stays exempt whether its variable is unset or holds a harmless value.
/// Only a value that really is a credential adds a report, and it names the
/// variable without printing the value.
///
/// Service-local: the check is a positional grep on the `environment:` map
/// of this service. These are surfaced so the operator can move them to
/// `secrets:`; the wider question of whether the project declares
/// `secrets:` is not in scope.
pub fn check_secret_in_environment(
	name: &str,
	service: &Service,
	_file: &ComposeFile,
) -> Vec<Finding> {
	let mut out = Vec::new();
	for (key, value) in service.environment.to_map() {
		let key_segments = super::segments(&key);
		if !key_segments
			.iter()
			.any(|s| SECRET_NAME_SEGMENTS.contains(&s.as_str()))
		{
			// Any name: a URL that carries a password is a secret whatever
			// the variable is called. The name-based path below does not
			// need to see it again; it is flagged once, here.
			if value.as_deref().is_some_and(url_carries_password) {
				out.push(url_finding(name, &key));
			}
			continue;
		}
		if value.is_none() {
			// Bare key: inherited from the host. Not a published secret.
			continue;
		}
		// The `_FILE` suffix is the operator's signal that the value is a
		// path to a file the application reads at runtime, not a secret
		// in the environment. Tested as "the last segment is FILE" so the
		// `_`, `-`, `.` and camelCase split the helper already does is
		// reused: `POSTGRES_PASSWORD_FILE`, `MY_KEY_FILE`,
		// `KEY-FILE`, `KeyFile` all reach the same conclusion; a name
		// like `PASSWORD_FILE_BACKUP` does not and still fires.
		//
		// The suffix alone is not enough: a literal password written
		// into a `_FILE` key (`POSTGRES_PASSWORD_FILE:
		// hunter2-real-password`) is still a literal password. The
		// exemption holds only when the value is path-shaped: it starts
		// with `/`, `./`, or `../`. Any other value falls through to the
		// flagging rule like a value under any other secret-bearing key.
		if key_segments.last().is_some_and(|s| s == "FILE")
			&& value
				.as_deref()
				.is_some_and(|v| v.starts_with('/') || v.starts_with("./") || v.starts_with("../"))
		{
			continue;
		}
		// The four name forms in `names_no_secret` hold no secret. A
		// password in a URL is still a password, so that check runs
		// first and reports it, and the key is otherwise left alone.
		if let Some(text) = value.as_deref() {
			if names_no_secret(&key_segments, text, service) {
				if url_carries_password(text) {
					out.push(url_finding(name, &key));
				}
				continue;
			}
		}
		// The empty-value branch used to skip here. That branch is what
		// made the verdict depend on the caller's shell: an unset
		// `${VAR}` reference resolves to the empty string at parse time,
		// so `KEY=${VAR}` produced an empty value and was skipped, while
		// `KEY=${VAR}` with `VAR` exported produced the literal and was
		// flagged. The risk is the same in both cases: the secret ends up
		// in the container's environment whether it was authored as a
		// literal or interpolated from `${VAR}`. Move it to `secrets:`.
		out.push(finding(
			name,
			"secret_in_environment",
			&format!("environment: {key} is set in compose; move it to secrets:"),
		));
	}
	out
}

/// The finding for a URL that carries a password. It names the variable and
/// never the value.
fn url_finding(name: &str, key: &str) -> Finding {
	finding(
		name,
		"secret_in_environment",
		&format!("environment: {key} holds a password in its URL; move it to secrets:"),
	)
}

/// Whether a key whose name has a secret-bearing segment holds no secret, by
/// one of four forms: (a) a duration name (`TTL`, `EXPIRY`, `LIFETIME` as the
/// last segment) with a duration value; (b) an identifier (`KEY` then `ID` as
/// the last two segments) that names no password, secret or token; (c) a
/// public value (`SITE` `KEY` as the last two segments, or `PUBLIC` or
/// `PUBLISHABLE` as a segment) that names no password, secret, token or other
/// word in `NOT_PUBLIC`: a name that says public and one of those contradicts
/// itself, so it is reported; (d) a value that
/// is the source or target of one of this service's own `secrets:` entries,
/// under a key with no
/// `PASSWORD` segment. A `PASSWORD` key holding the name of a mounted secret is
/// the application taking that text as the password, so it is reported. A value
/// with the shape of a private credential is never exempt, under any of the
/// four forms: a private key under the wrong name is reported.
///
/// Doubt goes to the report. A name or value that fits none of these forms is
/// reported as before, because a wrong exemption would hide a real secret and
/// a wrong report only costs the operator a look.
fn names_no_secret(segments: &[String], value: &str, service: &Service) -> bool {
	// A value with the shape of a private credential is never exempt, whatever
	// the name says: a private key under the wrong name is the mistake to report.
	if looks_private(value) {
		return false;
	}
	let has = |word: &str| segments.iter().any(|s| s == word);
	let n = segments.len();
	let ends_with = |a: &str, b: &str| n >= 2 && segments[n - 2] == a && segments[n - 1] == b;
	let duration_name = segments
		.last()
		.is_some_and(|s| matches!(s.as_str(), "TTL" | "EXPIRY" | "LIFETIME"));
	let duration = duration_name && is_duration(value);
	let identifier = ends_with("KEY", "ID") && !has("PASSWORD") && !has("SECRET") && !has("TOKEN");
	let public = (ends_with("SITE", "KEY") || has("PUBLIC") || has("PUBLISHABLE"))
		&& !NOT_PUBLIC.iter().any(|word| has(word));
	let mounted = !has("PASSWORD")
		&& service
			.secrets
			.iter()
			.any(|entry| entry.source() == value || entry.target() == Some(value));
	duration || identifier || public || mounted
}

/// Words that contradict a public name. A name that says public and also says
/// one of these (`NEXT_PUBLIC_WALLET_PRIVATE_KEY`, `NON_PUBLIC_API_KEY`) cannot
/// hold a public value, so it is reported. `PASSWORD`, `SECRET` and `TOKEN` are
/// here as well, as before.
const NOT_PUBLIC: &[&str] = &[
	"PASSWORD", "SECRET", "TOKEN", "PRIVATE", "ADMIN", "ROOT", "MASTER", "SERVICE", "ROLE", "NON",
	"NOT",
];

/// Prefixes of the tokens and keys that services issue as credentials, compared
/// as written and case sensitively. The families: Stripe (`sk_`, `rk_`), webhook
/// signing (`whsec_`), GitHub (`ghp_`, `github_pat_`, `gho_`, `ghu_`, `ghs_`,
/// `ghr_`), GitLab (`glpat-`, `glptt-`, `glsoat-`, `gloas-`, `glrt-`), Slack
/// (`xoxb-`, `xoxp-`, `xoxa-`, `xoxr-`, `xoxs-`, `xoxe-`, `xoxe.`, `xapp-`),
/// Shopify (`shpat_`, `shpss_`, `shpca_`, `shppa_`), DigitalOcean (`dop_v1_`,
/// `doo_v1_`, `dor_v1_`), SendGrid (`SG.`), PyPI (`pypi-`), Hugging Face (`hf_`,
/// `api_org_`), npm (`npm_`) and Google OAuth (`ya29.`). AWS access key ids
/// (`AKIA`, `ASIA`) are not listed: they are identifiers, form (b). A JWT (`eyJ`)
/// is not listed either, since it is often the public key of a service. A public
/// name on a private value is the mistake worth reporting.
pub const PRIVATE_VALUE_PREFIXES: &[&str] = &[
	"sk_",
	"sk-",
	"rk_",
	"whsec_",
	"ghp_",
	"github_pat_",
	"gho_",
	"ghu_",
	"ghs_",
	"ghr_",
	"glpat-",
	"glptt-",
	"glsoat-",
	"gloas-",
	"glrt-",
	"xoxb-",
	"xoxp-",
	"xoxa-",
	"xoxr-",
	"xoxs-",
	"xoxe-",
	"xoxe.",
	"xapp-",
	"shpat_",
	"shpss_",
	"shpca_",
	"shppa_",
	"dop_v1_",
	"doo_v1_",
	"dor_v1_",
	"SG.",
	"pypi-",
	"hf_",
	"api_org_",
	"npm_",
	"ya29.",
];

/// Whether a value has the shape of a private credential: one of
/// `PRIVATE_VALUE_PREFIXES`, or a PEM private key header anywhere in it. Every
/// prefix of the list begins with a letter, so whatever comes before the first
/// ASCII letter or digit (quotes, spaces, marks that are not visible) is dropped
/// first: a value pasted with such marks in front is still the credential. The
/// PEM header is looked for anywhere in the value. The comparison stays case
/// sensitive.
fn looks_private(value: &str) -> bool {
	let value = value.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
	value.contains("PRIVATE KEY")
		|| PRIVATE_VALUE_PREFIXES
			.iter()
			.any(|prefix| value.starts_with(prefix))
}

/// A duration value: empty after trimming, or a number with at most one `.`
/// between digits, then nothing or one unit (`ms`, `s`, `m`, `h`, `d`, `w`, in
/// either case).
fn is_duration(value: &str) -> bool {
	let value = value.trim();
	if value.is_empty() {
		return true;
	}
	let lower = value.to_ascii_lowercase();
	let number = ["ms", "s", "m", "h", "d", "w"]
		.iter()
		.find_map(|unit| lower.strip_suffix(*unit))
		.unwrap_or(lower.as_str());
	match number.split_once('.') {
		None => is_digits(number),
		Some((whole, fraction)) => is_digits(whole) && is_digits(fraction),
	}
}

fn is_digits(text: &str) -> bool {
	!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// Whether a value holds a URL whose authority carries a password. A URL
/// starts at a separator-delimited token that holds `scheme://`; a comma or
/// whitespace splits the value only where the next token opens a URL, so an
/// unencoded `,`, `#`, `?`, `/` or space inside a password stays in its URL.
/// The value is never returned or echoed; the caller learns yes or no only.
fn url_carries_password(value: &str) -> bool {
	let mut starts = vec![0];
	for (i, ch) in value.char_indices() {
		if is_url_separator(ch) {
			let token_start = i + ch.len_utf8();
			let token = value[token_start..]
				.split(is_url_separator)
				.next()
				.unwrap_or("");
			if opens_url(token) {
				starts.push(token_start);
			}
		}
	}
	starts.iter().enumerate().any(|(n, &start)| {
		let end = starts.get(n + 1).copied().unwrap_or(value.len());
		url_has_password(value[start..end].trim_end_matches(is_url_separator))
	})
}

fn is_url_separator(ch: char) -> bool {
	ch == ',' || ch.is_whitespace()
}

/// A token opens a URL when its first `://` follows a scheme.
fn opens_url(token: &str) -> bool {
	token
		.find("://")
		.is_some_and(|p| scheme_before(&token[..p]))
}

/// One URL, from its scheme on. The authority runs to the first `/`; an
/// unencoded `?`, `#` or `,` may still sit inside a password.
///
/// With an `@` in the authority, the userinfo is everything before the last
/// `@`, and a `:` in it opens the password, empty or not. Without one, the
/// text after the authority's first `:` decides: a leading port (digits then
/// the end, `/`, `?` or `#`) is no password; otherwise an `@` later in the
/// URL ends a password that starts after the `:`.
fn url_has_password(url: &str) -> bool {
	let Some(pos) = url.find("://") else {
		return false;
	};
	if !scheme_before(&url[..pos]) {
		return false;
	}
	let rest = &url[pos + 3..];
	let authority_end = rest.find('/').unwrap_or(rest.len());
	let authority = &rest[..authority_end];
	if let Some(at) = authority.rfind('@') {
		// `user:@host` counts: an unset `${VAR}` password resolves to nothing,
		// and the verdict must not depend on the caller's shell.
		return authority[..at].contains(':');
	}
	// An IPv6 host is written in brackets and holds colons of its own.
	let host_end = if authority.starts_with('[') {
		authority.find(']').map_or(0, |at| at + 1)
	} else {
		0
	};
	let Some(colon) = authority[host_end..].find(':').map(|at| host_end + at) else {
		return false;
	};
	let tail = &rest[colon + 1..];
	if starts_with_port(tail) {
		return false;
	}
	tail.rfind('@').is_some_and(|at| at > 0)
}

/// Digits, then the end of the text or `/`, `?` or `#`.
fn starts_with_port(text: &str) -> bool {
	let digits = text.bytes().take_while(u8::is_ascii_digit).count();
	digits > 0 && matches!(text.as_bytes().get(digits), None | Some(b'/' | b'?' | b'#'))
}

/// True when the text ends in a scheme: a `[a-zA-Z0-9+.-]` run that holds a
/// letter (the case is not significant), with any characters before the run
/// discarded.
fn scheme_before(prefix: &str) -> bool {
	let run_start = prefix
		.bytes()
		.rposition(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-')))
		.map_or(0, |i| i + 1);
	prefix.as_bytes()[run_start..]
		.iter()
		.any(|b| b.is_ascii_alphabetic())
}
