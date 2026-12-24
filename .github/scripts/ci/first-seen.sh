#!/usr/bin/env bash
#
# Say for how long this repository has seen what a dependency pull request proposes.
#
# Usage: first-seen.sh <pull request number> <head sha> <base branch>
# Prints one word:
#   new      not seen before: the mark is written now and the clock starts;
#   young    marked less than MIN_AGE_DAYS ago;
#   ready    marked at least MIN_AGE_DAYS ago;
#   held     it changes a path under HOLD_PATHS, or brings a new Cargo.lock entry of a name in
#            HOLD_DEPS;
#   unknown  it cannot be said. Never counted as seen long enough.
#
# What is proposed is the difference between the tree of the merge base and the tree of the head
# named, both read by their hashes: nothing comes from the list of files the pull request shows at
# the moment. What is hashed is, for each file that is new or whose content or mode differs, in byte
# order of the paths:
#   a line "file <path> <old mode> <new mode>" (tab separated, 000000 for a new file);
#   its unified diff with one line of context, without the two header lines, every hunk header
#   replaced by a bare "@@".
# So a line added, taken away or moved, or another mode, is another proposal, and a rebase that
# leaves the changed lines and their neighbours as they were is the same one. A removed file (a
# rename is one), a link or a submodule is for a person.
#
# The mark is a comment of the Actions bot on the pull request, never edited. Its date is the one
# GitHub gave it, and it is measured against GitHub's clock. A mark that is deleted or edited counts
# for nothing, so the clock starts again. Nothing is asked of anybody else and nothing is checked out.
#
# Environment: GH_TOKEN and REPO. HOLD_PATHS (path prefixes) and HOLD_DEPS (names), separated by
# spaces, that a person merges. MIN_AGE_DAYS (7).
set -euo pipefail
export LC_ALL=C

# Every call to GitHub has a deadline, so a hanging one cannot use up the time of the job.
# shellcheck disable=SC2032,SC2033 # timeout runs the program, not this function, which is meant
gh() { timeout "${GH_TIMEOUT:-60}" gh "$@"; }

: "${REPO:?REPO is required}"
[ "$#" -eq 3 ] || { echo "usage: first-seen.sh <number> <head sha> <base branch>" >&2; exit 2; }
number="$1" head="$2" base="$3"
HOLD_PATHS="${HOLD_PATHS:-}"
HOLD_DEPS="${HOLD_DEPS:-}"
MIN_AGE_DAYS="${MIN_AGE_DAYS:-7}"
BOT="github-actions[bot]"
MAX_FILES=50

unknown() {
	echo "first-seen: #$number: $*" >&2
	echo unknown
	exit 0
}

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Every entry of a tree that is not a directory: path, mode, hash.
tree() { # <commit>
	gh api "repos/$REPO/git/trees/$1?recursive=1" \
		--jq 'if .truncated then error("truncated") else .tree[] | select(.type != "tree") | [.path, .mode, .sha] | @tsv end'
}
blob() { # <hash> <file>
	gh api -H 'Accept: application/vnd.github.raw+json' "repos/$REPO/git/blobs/$1" >"$2"
}
cargo_packages() {
	awk 'function flush() { if (n != "") print n "\t" v "\t" s "\t" c; n = v = s = c = "" }
		/^\[\[package\]\]/ { flush() } /^name = / { n = $3 } /^version = / { v = $3 }
		/^source = / { s = $3 } /^checksum = / { c = $3 } END { flush() }' "$1" | tr -d '"'
}

merge_base="$(gh api "repos/$REPO/compare/$base...$head" --jq .merge_base_commit.sha)" || unknown "no merge base"
[[ "$merge_base" =~ ^[0-9a-f]{40}$ && "$head" =~ ^[0-9a-f]{40}$ ]] || unknown "no merge base"
tree "$merge_base" >"$work/tree.old" || unknown "the tree of the merge base cannot be read"
tree "$head" >"$work/tree.new" || unknown "the tree of the head cannot be read"
if [ ! -s "$work/tree.old" ] || [ ! -s "$work/tree.new" ]; then unknown "an empty tree"; fi
# One line for each entry that differs: path, old mode, old hash, new mode, new hash.
awk -F'\t' -v OFS='\t' 'FNR == NR { mode[$1] = $2; hash[$1] = $3; next }
	!($1 in mode) { print $1, "000000", "-", $2, $3; next }
	{ if (mode[$1] != $2 || hash[$1] != $3) print $1, mode[$1], hash[$1], $2, $3; delete mode[$1] }
	END { for (p in mode) print p, mode[p], hash[p], "000000", "-" }' "$work/tree.old" "$work/tree.new" |
	sort >"$work/changed"

# Both ends of a rename are entries here, and so is a link put where a held directory was.
for prefix in $HOLD_PATHS; do
	while IFS=$'\t' read -r path _; do
		case "$path" in
		"${prefix%/}" | "$prefix"*)
			echo held
			exit 0
			;;
		esac
	done <"$work/changed"
done
[ "$(grep -c . "$work/changed")" -le "$MAX_FILES" ] || unknown "more than $MAX_FILES files"

: >"$work/proposed"
added=0
while IFS=$'\t' read -r path old_mode old_hash new_mode new_hash; do
	[[ "$path" =~ ^[A-Za-z0-9._/@+-]+$ && "$path" != *..* ]] || unknown "a path this cannot read"
	[ "$new_mode" != 000000 ] || unknown "$path is removed or renamed"
	for mode in "$old_mode" "$new_mode"; do
		case "$mode" in 000000 | 100644 | 100755) ;; *) unknown "$path is not a plain file" ;; esac
	done
	: >"$work/old"
	[ "$old_hash" = - ] || blob "$old_hash" "$work/old" || unknown "$path cannot be read"
	blob "$new_hash" "$work/new" || unknown "$path cannot be read"
	rc=0
	diff -a -U1 "$work/old" "$work/new" >"$work/diff" || rc=$?
	[ "$rc" -le 1 ] || unknown "$path cannot be compared"
	sed -e '1,2d' -e 's/^@@ .*/@@/' "$work/diff" >"$work/patch"
	printf 'file\t%s\t%s\t%s\n' "$path" "$old_mode" "$new_mode" >>"$work/proposed"
	cat "$work/patch" >>"$work/proposed"
	if grep -q '^+' "$work/patch"; then added=1; fi
	case "$path" in
	Cargo.lock | */Cargo.lock)
		new="$(comm -13 <(cargo_packages "$work/old" | sort) <(cargo_packages "$work/new" | sort) | cut -f1)"
		for dep in $HOLD_DEPS; do
			if grep -qxF -- "$dep" <<<"$new"; then
				echo held
				exit 0
			fi
		done
		;;
	esac
done <"$work/changed"
[ "$added" = 1 ] || unknown "it adds no line"

print="$(sha256sum <"$work/proposed")"
mark="<!-- dependabot-first-seen: ${print%% *} -->"
seen="$(gh api --paginate "repos/$REPO/issues/$number/comments?per_page=100" \
	--jq ".[] | select(.user.login == \"$BOT\" and .updated_at == .created_at and (.body | startswith(\"$mark\"))) | .created_at")" ||
	unknown "the comments cannot be read"
if [ -z "$seen" ]; then
	gh api -X POST "repos/$REPO/issues/$number/comments" \
		-f body="$mark"$'\n'"What this proposes was seen today. It is not merged by itself before $MIN_AGE_DAYS days have passed." >/dev/null ||
		unknown "the mark cannot be written"
	echo new
	exit 0
fi
first="$(sort <<<"$seen" | sed -n '1p')"
seconds="$(date -u -d "$first" +%s)" || unknown "the mark has no date"
# The clock of GitHub, which dated the mark, not the one of the runner.
date="$(gh api -i rate_limit | tr -d '\r' | sed -n 's/^[Dd]ate: //p')" || date=""
[ -n "$date" ] || unknown "GitHub's time cannot be read"
now="$(date -u -d "$date" +%s)" || unknown "GitHub's time cannot be read"
if [ $((now - seconds)) -ge $((MIN_AGE_DAYS * 86400)) ]; then echo ready; else echo young; fi
