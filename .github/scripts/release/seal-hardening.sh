#!/usr/bin/env bash
# Check that the Linux binaries of a release carry the hardening they are documented with.
# Usage: seal-hardening.sh VERSION
# Run in the folder that holds the files of the release.
#
# Static PIE, full RELRO, non-executable stack, stripped: measured by hand on 5.7.0 and documented
# in docs/threat-model.md, and until the sealing job ran this nothing in the release asked for
# them. They come from rustc's musl defaults and [profile.release], not from anything named in
# the workflow, so a toolchain bump or a stray RUSTFLAGS in a build step would drop one and the
# release would sign and publish it. Checked over the two raw binaries and the binary inside each
# .deb, before signing, so a failure burns nothing: the release is not immutable yet.
# check-hardening.sh has its own tests, which build one control per property.
set -euo pipefail

version="${1:?usage: seal-hardening.sh VERSION}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

for arch in amd64 arm64; do
	dpkg-deb -x "podup_${version}_${arch}.deb" "$RUNNER_TEMP/deb-${arch}"
done
bash "$here/../hardening/check-hardening.sh" \
	podup-linux-x86_64 \
	podup-linux-arm64 \
	"$RUNNER_TEMP/deb-amd64/usr/bin/podup" \
	"$RUNNER_TEMP/deb-arm64/usr/bin/podup"
