// clippy.toml lists the writing macros for the whole workspace, and CI lints
// with `-D warnings`. This script prints cargo's own `cargo:` directives, which
// cargo reads from its standard output, so the output rule does not apply here.
#![allow(clippy::disallowed_macros)]
// The filter links as a static PIE on aarch64 musl exactly as podup does; the
// logic lives in the root build script, which this file includes.
include!("../build.rs");
