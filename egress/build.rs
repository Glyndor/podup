// The proxy links as a static PIE on aarch64 musl exactly as podup does; the
// logic lives in the root build script, which this file includes.
include!("../build.rs");
