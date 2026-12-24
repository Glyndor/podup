# Fuzzing

Coverage-guided fuzz targets for podup's untrusted-input surfaces, built on
[`cargo-fuzz`](https://github.com/rust-fuzz/cargo-fuzz) (libFuzzer).

## Targets

The sources sit in `fuzz_targets/<group>/` (`compose`, `values`, `wire`, `host`, `update`) so no folder grows past the twenty-entry limit; a target is still named by its `[[bin]]`, and `fuzz/seeds/<target>/` keeps the flat names.

| Target | Surface |
|--------|---------|
| `parse_compose` | Full compose parse: substitution, YAML, anchor/alias merge keys, type coercion (`parse_str` / `parse_str_raw`) |
| `compose_tree` | Up to six compose files and two env files that include, extend and `env_file` each other (cycles and missing files too), loaded through the public file API: the project interpolation budget, the include and extends caps |
| `substitute` | Variable substitution and its modifiers (`${VAR:-default}`, `${VAR:?err}`, escapes) |
| `size` | Memory / CPU / duration parsers (f64 → integer casts) |
| `dotenv` | dotenv quote/escape/comment/multi-line handling |
| `stream_frame` | libpod multiplexed frame header and JSON-line splitter over raw daemon bytes |
| `stream_ndjson` | libpod newline-delimited JSON stream decoding |
| `extract_tar` | container to host tar extraction (`cp`) on hostile archives |
| `ports` | Short and long port forms: no panic, accepted ports re-serialise and re-parse to themselves |
| `duration` | Pull-policy intervals against a wide-integer reference; float parsers never return a saturated cast |
| `ignore_glob` | `.dockerignore` matcher: no panic, bounded time, equal to a plain recursive matcher on short inputs |
| `cron_calendar` | crontab to `OnCalendar=`: no panic, deterministic, safe characters, same times as the cron line |
| `audit_bind_path` | Host path folding behind `audit`'s sensitive bind check: idempotent, folding only adds findings |
| `sanitize` | Terminal escaping of names and table cells: no control character survives, safe text unchanged |
| `libpod_json` | Every daemon response type decoded from arbitrary JSON, deep nesting and huge numbers included |
| `parse_version` | Release version parser behind the self-update comparison: no panic on a malformed tag |
| `expected_digest` | `SHA256SUMS` manifest lookup: no panic, and the digest handed back is 64 hex characters |
| `parse_latest_tag` | Release-metadata parser: no panic on a body that is not the expected JSON |
| `egress_head` | Request head of the egress proxy (`CONNECT` and absolute-form HTTP): no panic, the head limit holds, and the head sent on carries no line of the client's making |
| `ingress_policy` | Policy of the ingress filter: no panic, and an accepted policy keeps its rules sorted and its client table bounded |
| `ingress_head` | Request path of the ingress filter: no panic, and a head sent on has one blank line, at its end |

`audit_bind_path` compiles `internal/command_line/audit/check_sensitive_bind.rs` into the fuzz crate
(`fuzz/support/audit`), because the audit lives in the `podup` binary and a fuzz crate cannot link a binary.

The `dotenv` and `stream_frame` targets reach crate-private parsers through the
`test-helpers` feature (`podup::fuzz_api`), which is off by default and not part
of the published API.

## Running

Requires a nightly toolchain and `cargo-fuzz`:

```sh
rustup toolchain install nightly
cargo install cargo-fuzz

# Run one target (Ctrl-C to stop):
cargo +nightly fuzz run parse_compose

# Time-boxed (CI-style):
cargo +nightly fuzz run parse_compose -- -max_total_time=60 -rss_limit_mb=2048
```

Crashing inputs are written to `fuzz/artifacts/<target>/`; reproduce with
`cargo +nightly fuzz run <target> <artifact-path>`.
