#!/usr/bin/env bash
#
# A proposal waits seven days from the mark the job itself left. A stand-in for gh answers from
# files and records the marks written.
#
# Requires: bash, jq.
set -euo pipefail
export LC_ALL=C

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
SCRIPT="$HERE/.github/scripts/ci/first-seen.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
pass=0
fail=0
check() { # <description> <expected> <actual>
	if [ "$2" = "$3" ]; then
		pass=$((pass + 1))
		echo "ok    $1"
	else
		fail=$((fail + 1))
		echo "FAIL  $1"
		echo "        expected: $2"
		echo "        actual:   $3"
	fi
}

mkdir -p "$WORK/bin"
cat >"$WORK/bin/gh" <<'GH'
#!/usr/bin/env bash
filter=.
url=""
args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do
	case "${args[i]}" in
	--jq) filter="${args[i + 1]}" ;;
	repos/*) url="${args[i]}" ;;
	body=*) body="${args[i]#body=}" ;;
	esac
done
# The tree of one side, from its files: a path listed in modes has that mode, else 100644.
tree() { # <old|new>
	local path mode list="[]"
	while IFS= read -r path; do
		mode="$(awk -v p="$path" '$1 == p { print $2 }' "$CASE/modes.$1" 2>/dev/null)"
		list="$(jq --arg p "$path" --arg m "${mode:-100644}" --arg s "$(sha1sum <"$CASE/$1/$path" | cut -d' ' -f1)" \
			'. + [{type:"blob",path:$p,mode:$m,sha:$s}]' <<<"$list")"
	done < <(cd "$CASE/$1" && find . -type f | sed 's|^\./||')
	jq -n --argjson t "$list" --argjson c "$([ -e "$CASE/truncated" ] && echo true || echo false)" \
		'{truncated:$c,tree:([{type:"tree",path:".github",mode:"040000",sha:"x"}] + $t)}'
}
case "$*" in
*"-X POST"*)
	author="github-actions[bot]"; [ "${GH_TOKEN:-}" != app-token ] || author="glyndor-app[bot]"
	[ ! -e "$CASE/readonly" ] || exit 1
	jq -n --arg b "$body" --arg d "$(cat "$CASE/today")" --arg u "$author" \
		'[{user:{login:$u},created_at:$d,updated_at:$d,body:$b}]' >"$CASE/new.json"
	jq -s add "$CASE/comments.json" "$CASE/new.json" >"$CASE/all.json"
	mv "$CASE/all.json" "$CASE/comments.json"
	;;
"api -i rate_limit")
	[ ! -e "$CASE/timeless" ] || exit 1
	printf 'HTTP/2.0 200 OK\r\nContent-Type: application/json\r\nDate: %s\r\n\r\n{}\n' "$(date -u -R -d "$(cat "$CASE/today")" | sed 's/+0000/GMT/')"
	;;
*/compare/*) echo '{"merge_base_commit":{"sha":"1111111111111111111111111111111111111111"}}' | jq -r "$filter" ;;
*/comments*)
	[ ! -e "$CASE/deaf" ] || exit 1
	jq -r "$filter" "$CASE/comments.json"
	;;
# Only the two commits that are judged have a tree: a list read any other way finds nothing.
*/git/trees/1111111111111111111111111111111111111111\?*) tree old | jq -r "$filter" ;;
*/git/trees/2222222222222222222222222222222222222222\?*) tree new | jq -r "$filter" ;;
*/git/blobs/*)
	while IFS= read -r file; do
		[ "$(sha1sum <"$file" | cut -d' ' -f1)" != "${url##*/}" ] || exec cat "$file"
	done < <(find "$CASE/old" "$CASE/new" -type f)
	exit 1
	;;
*) exit 1 ;;
esac
GH
chmod +x "$WORK/bin/gh"

SHA_A=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
SHA_B=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
W=.github/workflows/a.yml
put() { # <case> <old|new> <path> <content>
	mkdir -p "$WORK/$1/$2/$(dirname "$3")"
	printf '%s\n' "$4" >"$WORK/$1/$2/$3"
}
given() { # <case> <path> <old content> <new content>
	put "$1" old "$2" "$3"
	put "$1" new "$2" "$4"
	# Something that does not change, as in any repository.
	put "$1" old README kept
	put "$1" new README kept
	[ -e "$WORK/$1/comments.json" ] || echo '[]' >"$WORK/$1/comments.json"
}
go() { # <case> <today at GitHub>
	echo "$2" >"$WORK/$1/today"
	PATH="$WORK/bin:$PATH" CASE="$WORK/$1" REPO=o/r HOLD_DEPS="sha2" HOLD_PATHS="scripts/release/" \
		bash "$SCRIPT" 4 2222222222222222222222222222222222222222 main 2>/dev/null
}
marks() { jq length "$WORK/$1/comments.json"; }
DAY1=2030-01-01T00:00:00Z
DAY7=2030-01-07T23:59:00Z
DAY8=2030-01-08T00:00:00Z

given a "$W" "uses: o/a@$SHA_A # v1" "uses: o/a@$SHA_B # v2"
check "the first time it is only marked" "new 1" "$(go a $DAY1) $(marks a)"
check "a day short of seven is young, and not marked again" "young 1" "$(go a $DAY7) $(marks a)"
check "seven days later it is ready" "ready" "$(go a $DAY8)"

between() { printf 'name: moved\njobs:\n  x:\n%s\n  y:\nend' "$1"; }
given base "$W" "$(printf 'jobs:\n  x:\nuses: o/a@%s # v1\n  y:' "$SHA_A")" "$(printf 'jobs:\n  x:\nuses: o/a@%s # v2\n  y:' "$SHA_B")"
go base $DAY1 >/dev/null
put base old "$W" "$(between "uses: o/a@$SHA_A # v1")"
put base new "$W" "$(between "uses: o/a@$SHA_B # v2")"
check "a rebase that leaves the change and its neighbours keeps the mark" "ready 1" "$(go base $DAY8) $(marks base)"

put base old "$W" "$(between "uses: o/a@$SHA_B # v1")"
put base new "$W" "$(between "uses: o/a@$SHA_A # v2")"
check "another pin starts the clock again" "new 2" "$(go base $DAY8) $(marks base)"

# A proposal is marked, then changes while what it adds stays the same.
changed() { # <case> <old> <new, first> <new, later>
	given "$1" "$W" "$2" "$3"
	go "$1" $DAY1 >/dev/null
	put "$1" new "$W" "$4"
}
list() { printf '%s\n' "$@"; }
changed from "$(list k1 v1 k2)" "$(list k1 v3 k2)" "$(list k1 v3 k2)"
put from old "$W" "$(list k1 v2 k2)"
check "the same bump from another version is another proposal" "new" "$(go from $DAY8)"
changed dropped "$(list k1 v1 k2 k3 k4 victim k5)" "$(list k1 v2 k2 k3 k4 victim k5)" "$(list k1 v2 k2 k3 k4 k5)"
check "one that also takes a line away is another proposal" "new" "$(go dropped $DAY8)"
changed shifted "$(list k1 step k2 k3 k4 k5 k6)" "$(list k1 k2 k3 step k4 k5 k6)" "$(list k1 k2 k3 k4 k5 step k6)"
check "one that moves a line elsewhere is another proposal" "new" "$(go shifted $DAY8)"
given moded "$W" "v1" "v2"
go moded $DAY1 >/dev/null
echo "$W 100755" >"$WORK/moded/modes.new"
check "one that also changes the mode is another proposal" "new" "$(go moded $DAY8)"
given alone "$W" "v1" "v2"
put alone old other x
put alone new other x
go alone $DAY1 >/dev/null
echo "other 100755" >"$WORK/alone/modes.new"
check "so is a mode changed on a second file" "new" "$(go alone $DAY8)"
given bare "$W" "v1" "v1"
echo "$W 100755" >"$WORK/bare/modes.new"
check "a change of mode alone adds no line" "unknown" "$(go bare $DAY8)"
given link "$W" "v1" "v2"
echo "$W 120000" >"$WORK/link/modes.new"
check "a link is for a person" "unknown" "$(go link $DAY8)"

given same .github/workflows/b.yml "x" "uses: o/a@$SHA_B # v2"
given first "$W" "x" "uses: o/a@$SHA_B # v2"
go first $DAY1 >/dev/null
cp "$WORK/first/comments.json" "$WORK/same/comments.json"
check "the same change in another file is another proposal" "new" "$(go same $DAY8)"

mark_of() { # <case> <jq change to the only mark>
	given "$1" "$W" "x" "uses: o/a@$SHA_B # v2"
	go "$1" $DAY1 >/dev/null
	jq "$2" "$WORK/$1/comments.json" >"$WORK/$1/c" && mv "$WORK/$1/c" "$WORK/$1/comments.json"
}
mark_of forged '.[0].user.login = "outsider"'
check "a mark written by someone else counts for nothing" "new" "$(go forged $DAY8)"
mark_of edited '.[0].updated_at = "2030-01-02T00:00:00Z"'
check "an edited mark counts for nothing" "new" "$(go edited $DAY8)"
mark_of deleted 'del(.[0])'
check "a deleted mark starts the clock again" "new young" "$(go deleted $DAY8) $(go deleted $DAY8)"
mark_of quoted '.[0].body |= "text\n" + .'
check "a mark quoted inside another text is not a mark" "new" "$(go quoted $DAY8)"

given deaf "$W" "x" "uses: o/a@$SHA_B # v2"
touch "$WORK/deaf/deaf"
check "comments that cannot be read are not ready, and nothing is written" "unknown 0" "$(go deaf $DAY8) $(marks deaf)"
given mute "$W" "x" "uses: o/a@$SHA_B # v2"
touch "$WORK/mute/readonly"
check "a mark that cannot be written is said" "unknown" "$(go mute $DAY8)"

given gone "$W" "x" "y"
rm "$WORK/gone/new/$W"
check "a removed file is for a person" "unknown" "$(go gone $DAY8)"
given renamed "$W" "x" "y"
mv "$WORK/renamed/new/$W" "$WORK/renamed/new/.github/workflows/c.yml"
check "so is a renamed one" "unknown" "$(go renamed $DAY8)"
given cut "$W" "x
y" "x"
check "a change that adds no line" "unknown" "$(go cut $DAY8)"
given fresh Dockerfile "x" "FROM a@sha256:1"
rm "$WORK/fresh/old/Dockerfile"
check "an added file is read whole, images included" "new young" "$(go fresh $DAY1) $(go fresh $DAY1)"

given guarded scripts/release/sign.sh "x" "y"
check "a path a person merges is held, and not marked" "held 0" "$(go guarded $DAY8) $(marks guarded)"
given out scripts/release/sign.sh "x" "x"
mv "$WORK/out/new/scripts/release/sign.sh" "$WORK/out/new/scripts/sign.sh"
check "a rename out of a held path is held" "held" "$(go out $DAY8)"
given entry "$W" "x" "y"
put entry new scripts/release "elsewhere"
check "something put where the held directory was is held" "held" "$(go entry $DAY8)"

many() { # <case> <how many files change>
	local i
	given "$1" "$W" "x" "y"
	for ((i = 1; i < $2; i++)); do
		put "$1" old "f$i" x
		put "$1" new "f$i" y
	done
}
many fifty 50
check "fifty files are read" "new" "$(go fifty $DAY8)"
many over 51
check "more are not" "unknown" "$(go over $DAY8)"
given huge "$W" "x" "y"
touch "$WORK/huge/truncated"
check "a tree that is not the whole one" "unknown" "$(go huge $DAY8)"

given timeless "$W" "x" "y"
go timeless $DAY1 >/dev/null
touch "$WORK/timeless/timeless"
check "without GitHub's time nothing is ready" "unknown" "$(go timeless $DAY8)"
given past "$W" "x" "y"
go past 2020-01-01T00:00:00Z >/dev/null
check "the age is GitHub's clock, not the runner's" "young" "$(go past 2020-01-02T00:00:00Z)"

lock() { printf '[[package]]\nname = "%s"\nversion = "%s"\nchecksum = "%s"\n' "$@"; }
given crate Cargo.lock "$(lock sha2 0.10.8 aa)" "$(lock sha2 0.10.9 bb)"
check "a held crate is held though only its version line is new" "held 0" "$(go crate $DAY1) $(marks crate)"
given other Cargo.lock "$(lock rustls 0.1.0 aa)" "$(lock rustls 0.1.1 bb)"
check "another crate is marked" "new" "$(go other $DAY1)"

# The mark counts only when the Actions bot wrote it. A mark that the app's login wrote is not this job's
# mark, so the proposal is new again on the next pass, and the job writes its mark with its own token.
app_go() { # <case> <today at GitHub>
	echo "$2" >"$WORK/$1/today"
	PATH="$WORK/bin:$PATH" CASE="$WORK/$1" REPO=o/r HOLD_DEPS="sha2" HOLD_PATHS="scripts/release/" GH_TOKEN=app-token \
		bash "$SCRIPT" 4 2222222222222222222222222222222222222222 main 2>/dev/null
}
given appmark "$W" "x" "uses: o/a@$SHA_B # v2"
check "a mark the app's login wrote does not count: the next week it is new again" "new new" "$(app_go appmark $DAY1) $(app_go appmark $DAY8)"
given jobmark "$W" "x" "uses: o/a@$SHA_B # v2"
check "a mark the job's own token wrote counts a week later" "new ready" "$(go jobmark $DAY1) $(go jobmark $DAY8)"

# A call with the wrong number of arguments is refused before anything is read: status 2, the usage on
# stderr, nothing on stdout, and no call to gh. The wrapper records every call and then runs the stand-in.
usage_case() { # <arguments>: -> status; the output is in $WORK/usage-out and $WORK/usage-err
	local rc=0
	rm -rf "$WORK/usage" && mkdir -p "$WORK/usage/bin"
	: >"$WORK/usage-calls"
	printf '#!/usr/bin/env bash\necho "$*" >>"%s"\nexec "%s/bin/gh" "$@"\n' "$WORK/usage-calls" "$WORK" >"$WORK/usage/bin/gh"
	chmod +x "$WORK/usage/bin/gh"
	PATH="$WORK/usage/bin:$PATH" CASE="$WORK/usage" REPO=o/r bash "$SCRIPT" "$@" >"$WORK/usage-out" 2>"$WORK/usage-err" || rc=$?
	echo "$rc"
}
rc="$(usage_case 4 2222222222222222222222222222222222222222)"
check "two arguments are refused with status 2" "2" "$rc"
check "and print nothing on stdout" "0" "$(wc -c <"$WORK/usage-out")"
check "and say their usage on stderr" "1" "$(grep -c '^usage: first-seen.sh' "$WORK/usage-err")"
check "and call no gh" "0" "$(grep -c . "$WORK/usage-calls")"
rc="$(usage_case 4 2222222222222222222222222222222222222222 main extra)"
check "four arguments are refused with status 2" "2" "$rc"

echo "$pass passed, $fail failed"
printf 'DONE %s %d %d\n' "${BASH_SOURCE[0]##*/}" "$pass" "$fail"
[ "$fail" -eq 0 ]
