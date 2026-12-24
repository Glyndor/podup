#!/usr/bin/env bash
#
# The wiring of release.yml that only shows once everything is built: what the
# release job waits for, the permissions each job is granted, the folder each
# step runs in, `--verify-tag`, what `attest` covers against what
# verify-provenance.sh asks for, and the names the artifacts carry.
#
# release_wiring/wiring.py holds the assertions; release_wiring/mutants.py
# changes the real workflow one fact at a time and fails if any change goes
# unreported. Both read the workflow as it ships.
#
# Requires: python3 with PyYAML.
set -u

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
DIR="${WIRING_DIR:-$HERE/tests/scripts/shell/workflow_lint/release_wiring}"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
pass=0
fail=0

check() { # <description> <expected> <actual>
	if [ "$2" = "$3" ]; then
		echo "ok    $1"
		pass=$((pass + 1))
	else
		echo "FAIL  $1"
		echo "        expected: $2"
		echo "        actual:   $3"
		fail=$((fail + 1))
	fi
}

check "the shipped release.yml has no wiring problem" "" "$(python3 "$DIR/wiring.py" 2>&1)"

out="$(python3 "$DIR/mutants.py" 2>&1)"
check "no mutant of the wiring survives" "" "$(printf '%s\n' "$out" | grep '^SURVIVED' || true)"
check "the mutants ran (at least thirty)" 1 "$(printf '%s\n' "$out" | awk '/^killed/ {print ($2 >= 30)}')"

# The SBOM of each .deb is made for the target and the features that debian/rules builds it with. The workflow
# is the real one; the rules are a copy with one fact changed, and the wiring has to say which.
RULES="$HERE/debian/rules"
rules_say() { # <sed expression applied to a copy of debian/rules> -> what wiring.py reports
	sed "$1" "$RULES" >"$WORK/rules"
	PODUP_DEBIAN_RULES="$WORK/rules" python3 "$DIR/wiring.py" 2>&1 || true
}
check "the copy of debian/rules that is not changed has no problem" "" "$(rules_say 's/^$//')"
check "the target of amd64 changed in the rules is reported" 1 "$(rules_say 's/^RUST_TARGET_amd64 = .*/RUST_TARGET_amd64 = x86_64-unknown-linux-gnu/' | grep -c 'SBOM of the amd64 .deb is made for x86_64-unknown-linux-musl and debian/rules builds it for x86_64-unknown-linux-gnu')"
check "the target of arm64 changed in the rules is reported" 1 "$(rules_say 's/^RUST_TARGET_arm64 = .*/RUST_TARGET_arm64 = aarch64-unknown-linux-gnu/' | grep -c 'SBOM of the arm64 .deb is made for aarch64-unknown-linux-musl and debian/rules builds it for aarch64-unknown-linux-gnu')"
check "the features changed in the rules are reported, for both" 2 "$(rules_say 's/^CARGO_FEATURES = .*/CARGO_FEATURES = --features watch/' | grep -c "is made with \`--no-default-features --features watch,completions\` and debian/rules builds it with")"
check "an architecture added to the rules without an SBOM is reported" 1 "$(rules_say 's/^RUST_TARGET_arm64 = .*/&\nRUST_TARGET_riscv64 = riscv64gc-unknown-linux-musl/' | grep -c 'SBOM of the riscv64 .deb is not made')"
check "a rules file the check cannot read is reported and not passed" 1 "$(rules_say 's/RUST_TARGET_/XX_/' | grep -c 'no RUST_TARGET_<arch>')"

# The two steps of the sbom job, as they ship, run on an empty repository with a stand-in cargo that does what
# cargo-cyclonedx does in a workspace: one SBOM in the root and one in the folder of each member.
sbom_job() { # <directory> [extra file the stand-in writes] -> exit status of the two steps
	local repo="$1/repo" tools="$1/runner/tools"
	mkdir -p "$repo/.github/scripts/release" "$repo/egress" "$repo/yaml" "$tools"
	cp "$HERE/.github/scripts/release/expected-assets.py" "$repo/.github/scripts/release/"
	git -C "$repo" init -q
	git -C "$repo" add .github
	git -C "$repo" -c user.name=t -c user.email=t@example.invalid -c commit.gpgsign=false commit -qm scripts
	cat >"$tools/cargo" <<'SH'
#!/usr/bin/env bash
[ "$1" = cyclonedx ] || { echo '<html></html>'; exit 0; }
while [ "$1" != --override-filename ]; do shift; done
: >"$2.json"
: >"egress/$2.json"
: >"yaml/$2.json"
[ -z "${STRAY:-}" ] || : >"$STRAY"
SH
	: >"$tools/cargo-cyclonedx"
	: >"$tools/cargo-about"
	chmod +x "$tools/cargo"
	python3 - "$HERE/.github/workflows/reusable-release-build.yml" >"$1/steps.sh" <<'PY'
import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["sbom"]["steps"]
names = ("Generate per-target SBOMs and license attribution", "Nothing of the source changed and only the SBOMs were written")
for name in names:
    print("(\n" + next(s["run"] for s in steps if s.get("name") == name) + ")")
PY
	(cd "$repo" && STRAY="${2:-}" VERSION=6.0.0 RUNNER_TEMP="$1/runner" bash -eo pipefail "$1/steps.sh" >/dev/null 2>&1)
	echo "$?"
}
check "the SBOMs cargo-cyclonedx writes for egress do not fail the sbom job" 0 "$(sbom_job "$WORK/sbom")"
check "another file in egress still fails it" 1 "$(sbom_job "$WORK/sbom-egress" egress/stray.txt)"
check "another file in yaml still fails it" 1 "$(sbom_job "$WORK/sbom-yaml" yaml/stray.txt)"
check "another SBOM outside egress still fails it" 1 "$(sbom_job "$WORK/sbom-root" stray.cdx.json)"

# The harness itself: a wiring problem that is really there must make this
# script exit non-zero, not only print FAIL. A copy of the assertions with one
# problem planted is run in a child that must not do the same again.
if [ -z "${WIRING_DIR:-}" ]; then
	mkdir -p "$WORK/planted"
	cp "$DIR"/*.py "$WORK/planted/"
	sed -i 's/^    return out$/    return out + ["planted problem"]/' "$WORK/planted/wiring.py"
	sed -i "s#^REPO = .*#REPO = \"$HERE\"#" "$WORK/planted/wiring.py" "$WORK/planted/mutants.py"
	WIRING_DIR="$WORK/planted" bash "${BASH_SOURCE[0]}" >/dev/null 2>&1
	check "a wiring problem makes this test exit non-zero" 1 "$?"
fi

echo
echo "$pass passed, $fail failed"
printf 'DONE %s %d %d\n' "${BASH_SOURCE[0]##*/}" "$pass" "$fail"
[ "$fail" -eq 0 ]
