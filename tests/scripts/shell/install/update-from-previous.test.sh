#!/usr/bin/env bash
#
# The update check of .github/scripts/release/update-from-previous.sh starts from the release
# before the target by version order, and fails when the update leaves the version where it was
# or puts another one there. A stand-in for gh answers from files, and the podup binaries are
# shell stand-ins whose update rewrites their own version.
#
# Requires: bash, awk, sort, sha256sum or shasum.
set -euo pipefail
export LC_ALL=C

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
SCRIPT="$HERE/.github/scripts/release/update-from-previous.sh"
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

sha256_of() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum "$1" | awk '{ print $1 }'
	else
		shasum -a 256 "$1" | awk '{ print $1 }'
	fi
}

# The releases as gh lists them: newest first, a draft and a pre-release among them, and tags
# that are not vMAJOR.MINOR.PATCH. Out of version order on purpose: v7.2.0 is listed between
# v7.10.0 and v7.9.0.
mkdir -p "$WORK/bin" "$WORK/assets"
cat >"$WORK/releases" <<'LIST'
v8.0.0 draft
v7.10.0 published
v7.10.1-rc.1 prerelease
v7.2.0 published
nightly published
v7.9.2 prerelease
v7.9.0 published
LIST
echo v7.10.0 >"$WORK/latest"

# The podup stand-in. Its update reads the mode: ok installs the latest version, unchanged
# installs nothing, other installs 9.9.9.
cat >"$WORK/podup.tpl" <<'PODUP'
#!/usr/bin/env bash
VERSION=0.0.0
case "${1:-}" in
version)
	if [ "${2:-}" = --short ]; then echo "$VERSION"; else echo "podup version v$VERSION"; fi
	;;
update)
	# The first $(cat "$FAKE_LIMIT") answers of update are refusals for too many questions.
	left="$(cat "$FAKE_LIMIT")"
	if [ "$left" -gt 0 ]; then
		echo "$((left - 1))" >"$FAKE_LIMIT"
		echo "podup: error: update error: GitHub limited the questions from this address; try again later" >&2
		exit 1
	fi
	latest="$(cat "$FAKE_LATEST")"
	latest="${latest#v}"
	if [ "$VERSION" = "$latest" ]; then echo "podup is up to date (v$VERSION)"; exit 0; fi
	echo "update available: v$VERSION -> v$latest"
	case "$(cat "$FAKE_MODE")" in
	ok) sed "s/^VERSION=.*/VERSION=$latest/" "$0" >"$0.new" && mv "$0.new" "$0" ;;
	other) sed "s/^VERSION=.*/VERSION=9.9.9/" "$0" >"$0.new" && mv "$0.new" "$0" ;;
	unchanged) ;;
	esac
	chmod +x "$0"
	echo "updated to v$latest"
	;;
esac
PODUP

for tag in v7.2.0 v7.9.0 v7.10.0; do
	mkdir -p "$WORK/assets/$tag"
	sed "s/^VERSION=.*/VERSION=${tag#v}/" "$WORK/podup.tpl" >"$WORK/assets/$tag/podup-linux-x86_64"
	printf '%s  %s\n' "$(sha256_of "$WORK/assets/$tag/podup-linux-x86_64")" podup-linux-x86_64 \
		>"$WORK/assets/$tag/SHA256SUMS"
done

cat >"$WORK/bin/gh" <<'GH'
#!/usr/bin/env bash
# Stand-in for gh: the releases come from $FAKE_RELEASES, the assets from $FAKE_ASSETS.
set -euo pipefail
case "$1 $2" in
"release list")
	args=" $* "
	while read -r tag state; do
		case "$state" in
		draft) [[ "$args" == *" --exclude-drafts "* ]] && continue ;;
		prerelease) [[ "$args" == *" --exclude-pre-releases "* ]] && continue ;;
		esac
		echo "$tag"
	done <"$FAKE_RELEASES"
	;;
"release view")
	cat "$FAKE_LATEST"
	;;
"release download")
	tag="$3"
	shift 3
	dir="."
	names=()
	while [ $# -gt 0 ]; do
		case "$1" in
		--pattern) names+=("$2"); shift 2 ;;
		--dir) dir="$2"; shift 2 ;;
		*) echo "fake gh: unexpected argument $1" >&2; exit 1 ;;
		esac
	done
	for name in "${names[@]}"; do cp "$FAKE_ASSETS/$tag/$name" "$dir/"; done
	;;
*) echo "fake gh: unexpected $*" >&2; exit 1 ;;
esac
GH
chmod +x "$WORK/bin/gh"

run() { # <mode> <from> <to> [refusals]: sets out and code
	printf '%s\n' "$1" >"$WORK/mode"
	printf '%s\n' "${4:-0}" >"$WORK/limit"
	if out="$(env PATH="$WORK/bin:$PATH" FAKE_RELEASES="$WORK/releases" FAKE_ASSETS="$WORK/assets" \
		FAKE_LATEST="$WORK/latest" FAKE_MODE="$WORK/mode" FAKE_LIMIT="$WORK/limit" ASSET=podup-linux-x86_64 \
		SYSTEM="Linux x86_64" FROM_TAG="$2" TO_TAG="$3" UPDATE_RETRY_PAUSE_SECS=0 bash "$SCRIPT" 2>&1)"; then
		code=0
	else
		code=$?
	fi
}

# The release before v7.10.0 by version order is v7.9.0: not v7.2.0, which gh lists before it,
# and not a draft, a pre-release or a tag without the three numbers.
run ok "" ""
check "the update from the previous release succeeds" 0 "$code"
check "the previous release is v7.9.0 and the target is the latest, v7.10.0" 1 \
	"$(grep -c 'update-from-previous: from=v7.9.0 to=v7.10.0 ' <<<"$out")"
check "the second update says that podup is up to date" 1 "$(grep -c 'podup is up to date (v7.10.0)' <<<"$out")"

# An update that leaves the version where it was fails.
run unchanged "" ""
check "a version that does not change fails" 1 "$code"
check "the failure names the version that was left in place" 1 \
	"$(grep -c 'after the update podup reports v7.9.0; the published release is v7.10.0' <<<"$out")"

# An update that puts another version in place fails.
run other "" ""
check "a version that differs from the published one fails" 1 "$code"
check "the failure names the version that was installed" 1 \
	"$(grep -c 'after the update podup reports v9.9.9; the published release is v7.10.0' <<<"$out")"

# The two origins of a run of release.yml. A dispatch run carries no tag and takes the latest published release,
# which is what line 136 runs. A push run carries its tag, which must be the latest published release.
run ok "" "v7.10.0"
check "a push run for the latest published tag updates to it" 0 "$code"
check "the target of the push run is that tag" 1 \
	"$(grep -c 'update-from-previous: from=v7.9.0 to=v7.10.0 ' <<<"$out")"

run ok "" "v7.9.0"
check "a push run for a tag that is not the latest published release fails" 1 "$code"
check "the failure names both the tag of the run and the latest published release" 1 \
	"$(grep -c 'this run is for v7.9.0, but the latest published release is v7.10.0' <<<"$out")"

run ok "" "develop"
check "a push run whose head branch is not a tag fails" 1 "$code"
check "the failure says that the head branch is not a tag" 1 \
	"$(grep -c 'the run is for "develop", which is not a tag shaped' <<<"$out")"

# A refusal for too many questions is not a failed update: the update runs again, and succeeds
# when GitHub answers before the last of the three runs.
run ok "" "" 2
check "a refusal for too many questions, twice, then an answer, succeeds" 0 "$code"
check "the two refusals are retried, and the third run is the one that answers" 2 "$(grep -c 'podup: error: update error: GitHub limited' <<<"$out" || true)"
check "the second update says that podup is up to date" 1 "$(grep -c 'podup is up to date (v7.10.0)' <<<"$out")"

# A refusal that stays after the three runs is not judged: the script ends with its own code, and
# says so.
run ok "" "" 3
check "a refusal that stays after three runs ends with code 75" 75 "$code"
check "the message says that the update is not judged" 1 "$(grep -c 'update-from-previous: not judged: GitHub kept refusing' <<<"$out")"
check "the refusal is not reported as a failed update" 0 "$(grep -c 'podup update exited with' <<<"$out" || true)"

# The trigger and the job condition, read from the workflow. The workflow hangs from release.yml's completion
# and never from the release event: release.yml publishes with the token of its own run, and GitHub starts no
# workflow for an event that a run's token made.
WF="$HERE/.github/workflows/update-from-previous.yml"
rules="$(python3 -I - "$WF" <<'PY'
import sys

import yaml

spec = yaml.safe_load(open(sys.argv[1]))
on = spec.get("on", spec.get(True)) or {}
update = spec["jobs"]["update"]
report = spec["jobs"]["report"]
cond = " ".join(str(update.get("if", "")).split())
rep = " ".join(str(report.get("if", "")).split())
wr = on.get("workflow_run") or {}
rules = {
    "not-tied-to-release-event": "release" not in on,
    "workflow-run-of-release": wr.get("workflows") == ["release"] and wr.get("types") == ["completed"],
    "success-and-same-repo": "github.event.workflow_run.conclusion == 'success'" in cond
    and "github.event.workflow_run.head_repository.full_name == github.repository" in cond,
    "dispatch-origin": "github.event.workflow_run.event == 'workflow_dispatch'" in cond
    and "github.event.repository.default_branch" in cond,
    "push-origin-tag": "github.event.workflow_run.event == 'push' && "
    "startsWith(github.event.workflow_run.head_branch, 'v')" in cond,
    "to-tag-from-push-only": "github.event.workflow_run.event == 'push'" in str(update["env"]["TO_TAG"]),
    "report-only-after-update-failure": "needs.update.result == 'failure'" in rep,
}
for name, ok in rules.items():
    print(f"{name}: {'yes' if ok else 'no'}")
PY
)" || true
rule() { grep "^$1:" <<<"$rules" | cut -d' ' -f2 || true; }
check "the workflow is not tied to the release event" yes "$(rule not-tied-to-release-event)"
check "the workflow hangs from the completion of release.yml" yes "$(rule workflow-run-of-release)"
check "the update runs only for a successful run of this repository" yes "$(rule success-and-same-repo)"
check "the update runs for a dispatch of release.yml on the default branch" yes "$(rule dispatch-origin)"
check "the update runs for a push of a tag" yes "$(rule push-origin-tag)"
check "the target comes from a push run only" yes "$(rule to-tag-from-push-only)"
check "the report runs only when the update failed" yes "$(rule report-only-after-update-failure)"

echo
echo "passed: $pass  failed: $fail"
printf 'DONE %s %d %d\n' "${BASH_SOURCE[0]##*/}" "$pass" "$fail"
[ "$fail" -eq 0 ]
