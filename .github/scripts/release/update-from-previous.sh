#!/usr/bin/env bash
#
# Usage: update-from-previous.sh
#
# Proves that a machine running the release before the target can update to it
# with `podup update`. Every input comes through the environment:
#
#   ASSET      the release asset of this system (one of the six in expected-assets.py)
#   SYSTEM     the name of this system, written into the log (for example Linux x86_64)
#   TO_TAG     the tag of the push run of release.yml that started this; it must be the latest published
#              release. Empty means the latest published release (a dispatch run, or a manual run)
#   FROM_TAG   the release to start from; empty means the release before TO_TAG
#
# The release before is the one with the highest version below the target, by
# version order among the published releases: not drafts, not pre-releases, and
# only tags shaped vMAJOR.MINOR.PATCH. It is not the one before in date order.
#
# The starting binary is downloaded with gh and checked against that release's
# SHA256SUMS, then run from a temporary folder. `podup update` checks the
# signature of the new release itself; this script does not repeat that check.
set -euo pipefail
export LC_ALL=C

die() {
	echo "::error::update-from-previous: $*"
	exit 1
}

# GitHub refuses the releases API questions of a shared address for a while. That is not a
# failed update: podup update is run again after a pause, up to UPDATE_ATTEMPTS runs in all. A
# refusal that stays exits with NOT_JUDGED_EXIT and says so; it is neither passed nor failed.
RATE_LIMIT_MARK="GitHub limited the questions from this address"
UPDATE_ATTEMPTS=3
NOT_JUDGED_EXIT=75
UPDATE_RETRY_PAUSE_SECS="${UPDATE_RETRY_PAUSE_SECS:-60}"

tag_ok() {
	[[ "$1" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]
}

asset_ok() {
	case "$1" in
	podup-linux-x86_64 | podup-linux-arm64 | podup-darwin-arm64 | podup-darwin-x86_64 | \
		podup-windows-x86_64.exe | podup-windows-arm64.exe) return 0 ;;
	*) return 1 ;;
	esac
}

sha256_of() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum "$1" | awk '{ print $1 }'
	else
		shasum -a 256 "$1" | awk '{ print $1 }'
	fi
}

# The published releases, oldest first, one tag per line. The grep may find
# nothing, which is left to the caller to report.
published_in_order() {
	gh release list --exclude-drafts --exclude-pre-releases --limit 1000 --json tagName --jq '.[].tagName' |
		{ grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' || true; } |
		awk -F'[v.]' '{ print $2, $3, $4, $0 }' |
		sort -k1,1n -k2,2n -k3,3n |
		awk '{ print $4 }'
}

# The position of a tag in the ordered list, 1 for the oldest; nothing when the
# tag is not in the list.
position_of() {
	awk -v tag="$2" '$0 == tag { print NR; found = 1; exit } END { if (!found) exit 1 }' <<<"$1" || true
}

asset_ok "${ASSET:-}" || die "the asset \"${ASSET:-}\" is not a release asset of podup"

ORDER="$(published_in_order)"

# TO_TAG is the tag of a push run of release.yml, or empty for a dispatch run, which takes the latest published release.
# A tag that is not the latest published release fails, and the message names both.
if [ -n "${TO_TAG:-}" ]; then
	tag_ok "$TO_TAG" || die "the run is for \"$TO_TAG\", which is not a tag shaped vMAJOR.MINOR.PATCH"
fi
LATEST="$(gh release view --json tagName --jq '.tagName')"
TO_TAG="${TO_TAG:-$LATEST}"
tag_ok "$TO_TAG" || die "the target \"$TO_TAG\" is not a tag shaped vMAJOR.MINOR.PATCH"
[ "$TO_TAG" = "$LATEST" ] || die "this run is for $TO_TAG, but the latest published release is $LATEST"
TO_POS="$(position_of "$ORDER" "$TO_TAG")"
[ -n "$TO_POS" ] || die "$TO_TAG is not a published release"

if [ -n "${FROM_TAG:-}" ]; then
	tag_ok "$FROM_TAG" || die "the release \"$FROM_TAG\" to update from is not a tag shaped vMAJOR.MINOR.PATCH"
	FROM_POS="$(position_of "$ORDER" "$FROM_TAG")"
	[ -n "$FROM_POS" ] || die "$FROM_TAG is not a published release"
else
	[ "$TO_POS" -gt 1 ] || die "$TO_TAG is the oldest published release; there is nothing to update from"
	FROM_POS=$((TO_POS - 1))
	FROM_TAG="$(awk -v n="$FROM_POS" 'NR == n' <<<"$ORDER")"
fi
[ "$FROM_POS" -lt "$TO_POS" ] || die "$FROM_TAG is not older than $TO_TAG"

echo "update-from-previous: from=$FROM_TAG to=$TO_TAG system=$SYSTEM asset=$ASSET"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir "$WORK/from"
gh release download "$FROM_TAG" --pattern "$ASSET" --pattern SHA256SUMS --dir "$WORK/from"

expected="$(awk -v f="$ASSET" '$2 == f || $2 == "*" f { print $1 }' "$WORK/from/SHA256SUMS")"
[[ "$expected" =~ ^[0-9a-f]{64}$ ]] || die "SHA256SUMS of $FROM_TAG does not list $ASSET exactly once"
actual="$(sha256_of "$WORK/from/$ASSET")"
[ "$actual" = "$expected" ] || die "the sha256 of $ASSET from $FROM_TAG is $actual; its SHA256SUMS says $expected"
echo "sha256 of $ASSET from $FROM_TAG matches its SHA256SUMS"

case "$ASSET" in
*.exe) EXT=.exe ;;
*) EXT= ;;
esac
BIN="$WORK/podup$EXT"
mv "$WORK/from/$ASSET" "$BIN"
chmod +x "$BIN"

# Runs podup update and leaves its output in OUT; returns its exit status. A refusal for too many
# questions is retried after a pause, up to UPDATE_ATTEMPTS runs; if it stays, the script ends.
update_once() {
	local attempt=1 status
	while :; do
		status=0
		OUT="$("$BIN" update 2>&1)" || status=$?
		echo "$OUT"
		if [ "$status" -eq 0 ] || [[ "$OUT" != *"$RATE_LIMIT_MARK"* ]]; then
			return "$status"
		fi
		if [ "$attempt" -ge "$UPDATE_ATTEMPTS" ]; then
			echo "update-from-previous: not judged: GitHub kept refusing the questions of this address on $SYSTEM after $UPDATE_ATTEMPTS runs of podup update; the update was neither passed nor failed"
			exit "$NOT_JUDGED_EXIT"
		fi
		echo "update-from-previous: GitHub refused the questions of this address (run $attempt of $UPDATE_ATTEMPTS); waiting $UPDATE_RETRY_PAUSE_SECS seconds"
		sleep "$UPDATE_RETRY_PAUSE_SECS"
		attempt=$((attempt + 1))
	done
}

echo "--- podup version before the update"
"$BIN" version
echo "--- podup update"
update_once || die "podup update exited with $? on $SYSTEM"
echo "--- podup version after the update"
"$BIN" version
AFTER="v$("$BIN" version --short)"
[ "$AFTER" = "$TO_TAG" ] || die "after the update podup reports $AFTER; the published release is $TO_TAG"

echo "--- podup update again"
update_once || die "the second podup update exited with $? on $SYSTEM"
AGAIN="$OUT"
case "$AGAIN" in
*"is up to date"*) ;;
*) die "the second podup update did not say that podup is up to date" ;;
esac

echo "update-from-previous: $FROM_TAG -> $TO_TAG on $SYSTEM: ok"
