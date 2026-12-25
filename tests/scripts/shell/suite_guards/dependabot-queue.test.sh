#!/usr/bin/env bash
#
# A Dependabot security update is retargeted to develop and, when it may go, queued with the
# sign-off the queue needs. A stand-in for gh answers from files and records the writes.
#
# Requires: bash, jq.
set -euo pipefail
export LC_ALL=C

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
# The measuring script has a suite of its own; here it answers what the case says.
mkdir -p "$WORK/under"
cp "$HERE/.github/scripts/ci/dependabot-queue.sh" "$WORK/under/dependabot-queue.sh"
# shellcheck disable=SC2016 # the stand-in expands these, not this file
printf '#!/usr/bin/env bash\necho "$*" >"$CASE/measured"\ncat "$CASE/age" 2>/dev/null || echo ready\n' >"$WORK/under/first-seen.sh"
SCRIPT="$WORK/under/dependabot-queue.sh"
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
	esac
done
case "$1 $2" in
"pr list") jq -r "$filter" "$CASE/list.json" ;;
"pr view") cat "$CASE/$3.json" ;;
"pr edit") echo "$*" | tr '\n' ' ' >>"$CASE/done" && echo >>"$CASE/done" ;;
"api graphql")
	case "$*" in
	*after=c1*) cat "$CASE/history2.json" ;;
	*history*) cat "$CASE/history.json" ;;
	*enqueuePullRequest*)
		echo "enqueue $*" | tr '\n' ' ' >>"$CASE/done"
		echo >>"$CASE/done"
		[ ! -e "$CASE/refuse" ]
		;;
	*) echo "ID1 ${QUEUED:-false}" ;;
	esac
	;;
"api "*)
	case "$url" in
	*/pulls/4) jq -n --arg h "$(cat "$CASE/head" 2>/dev/null || echo 0123456789abcdef0123)" '{head:{sha:$h}}' | jq -r "$filter" ;;
	*/issues/4/events*) jq -r "$filter" "$CASE/events.json" ;;
	*/git/blobs/*) cat "$CASE/blob.${url##*/}" ;;
	*/issues\?*) jq "$filter" "$CASE/issues.json" 2>/dev/null || true ;;
	*) exit 1 ;;
	esac
	;;
"issue create") echo "$*" | tr '\n' ' ' >>"$CASE/done" && echo >>"$CASE/done" && echo https://github.com/o/r/issues/9 ;;
"issue comment") echo "$1 $2" >>"$CASE/done" ;;
*) exit 1 ;;
esac
GH
chmod +x "$WORK/bin/gh"

SOB="Signed-off-by: dependabot[bot] <support@github.com>"
config() { # a dependabot.yml whose every entry targets develop
	printf '%s\n' 'version: 2' 'updates:' '  # one' '  - package-ecosystem: "cargo"' '    directory: "/"' \
		'    target-branch: "develop"' '    groups:' '      g:' '        patterns:' '          - "*"' \
		'  - package-ecosystem: "pip"' "    target-branch: 'develop' # as the rest"
}
# The history of main, newest first: <oid> <parent> <date> <config: good, bad or none>. PAGE=2 writes
# the second page, which the first one then announces.
history() { # <case> <commit>...
	local dir="$WORK/$1" row oid parent date kind nodes="[]" more=false
	shift
	config >"$dir/blob.good"
	config | sed '/as the rest/d' >"$dir/blob.bad"
	for row in "$@"; do
		read -r oid parent date kind <<<"$row"
		nodes="$(jq --arg o "$oid" --arg p "$parent" --arg d "$date" --arg k "$kind" \
			'. + [{oid:$o,committedDate:$d,parents:{nodes:[{oid:$p}]},file:(if $k == "none" then null else {object:{oid:$k}} end)}]' <<<"$nodes")"
	done
	[ -z "${MORE:-}" ] || more=true
	jq -n --argjson n "$nodes" --argjson m "$more" \
		'{data:{repository:{ref:{target:{history:{pageInfo:{hasNextPage:$m,endCursor:"c1"},nodes:$n}}}}}}' >"$dir/history${PAGE:-}.json"
}
moved_by() { # <case> <login>...
	local dir="$WORK/$1"
	shift
	jq -n '[$ARGS.positional[] | {event:"base_ref_changed",actor:{login:.}}]' --args "$@" >"$dir/events.json"
}
BOT='github-actions[bot]'
pr() { # <case> <base> <state> <update type> [dependency] [author] [body]
	mkdir -p "$WORK/$1"
	jq -n --arg b "$2" \
		'[{number:4,author:{login:"app/dependabot"},isDraft:false,isCrossRepository:false,baseRefName:$b}]' >"$WORK/$1/list.json"
	jq -n --arg b "$2" --arg s "$3" --arg body "${7:-text}" --arg a "${6:-dependabot[bot]}" \
		--arg m "$(printf -- '- dependency-name: %s\n  update-type: version-update:semver-%s\n\n%s' "${5:-rustls}" "$4" "$SOB")" \
		--arg h "${HEAD_REF:-dependabot/cargo/fuzz/cargo-1}" --arg c "${CREATED:-2030-01-05T00:00:00Z}" \
		'{number:4,title:"chore: bump",body:$body,author:{login:"app/dependabot"},isDraft:false,isCrossRepository:false,createdAt:$c,
		  baseRefName:$b,headRefName:$h,headRefOid:"0123456789abcdef0123",mergeStateStatus:$s,changedFiles:1,
		  commits:[{oid:"0123456789abcdef0123",messageBody:$m,authors:[{login:$a}]}]}' >"$WORK/$1/4.json"
	history "$1" "c2 c1 2030-01-03T00:00:00Z good" "c1 c0 2030-01-02T00:00:00Z good" "c0 x 2030-01-01T00:00:00Z bad"
	if [ "$2" = develop ]; then moved_by "$1" "$BOT"; else moved_by "$1"; fi
}
go() { # <case>
	touch "$WORK/$1/done"
	PATH="$WORK/bin:$PATH" CASE="$WORK/$1" REPO=o/r HOLD_DEPS="ed25519-dalek sha2" \
		bash "$SCRIPT" >"$WORK/$1/out" 2>&1
}
count() { grep -c -- "$2" "$WORK/$1/done" || true; }
did() { grep -c . "$WORK/$1/done" || true; }

pr moved main CLEAN patch
go moved
check "one against main is retargeted and not queued yet" "1 0" "$(count moved 'pr edit 4 -R o/r --base develop') $(count moved enqueue)"

pr ok develop CLEAN patch
go ok
check "the sign-off is put in the body" "1" "$(count ok 'pr edit 4 -R o/r --body')"
check "and it is queued at the head that was read" "1" "$(count ok 'sha=0123456789abcdef0123')"

pr clean develop CLEAN patch rustls "" "notes

$SOB"
go clean
check "a body that already ends so is not rewritten" "0 1" "$(count clean 'pr edit') $(count clean enqueue)"

pr notes develop CLEAN patch rustls "" "Signed-off-by: Up Stream <up@example.com>
Co-authored-by: Up Stream <up@example.com>"
go notes
check "a trailer quoted from upstream is taken out" "0 1" "$(count notes 'up@example.com') $(count notes 'pr edit')"

HEAD_REF=dependabot/cargo/develop/cargo-1 pr version develop CLEAN patch
go version
check "a version update is not touched" "0" "$(did version)"

HEAD_REF=dependabot/cargo/develop/cargo-1 pr moved2 main CLEAN patch
go moved2
check "nor retargeted" "0" "$(did moved2)"

left() { # <case> <what>
	check "not shown to be a security update, written down and left: $2" "1 0 0" "$(count "$1" 'issue create') $(count "$1" 'pr edit') $(count "$1" enqueue)"
}
premise() { # <name> <base> <history>...
	local name="$1" base="$2"
	shift 2
	pr "$name" "$base" CLEAN patch
	history "$name" "$@"
	go "$name"
	left "$name" "$name"
}
premise tip-without main "c1 c0 2030-01-02T00:00:00Z bad" "c0 x 2030-01-01T00:00:00Z good"
premise on-develop develop "c1 x 2030-01-02T00:00:00Z bad"
premise no-file main "c1 x 2030-01-02T00:00:00Z none"
premise opened-before main "c2 c1 2030-01-06T00:00:00Z good" "c1 x 2030-01-02T00:00:00Z bad"
premise broken-run main "c2 c1 2030-01-06T00:00:00Z good" "c1 c0 2030-01-03T00:00:00Z bad" "c0 x 2030-01-01T00:00:00Z good"
premise gap-without-file main "c2 c1 2030-01-06T00:00:00Z good" "c1 c0 2030-01-03T00:00:00Z none" "c0 x 2030-01-01T00:00:00Z good"
# The commit that made the config right reached main by a merge: its date on main counts, not the
# date of the commit on the other side.
premise by-merge main "m2 c0 2030-01-06T00:00:00Z good" "d1 c0 2030-01-02T00:00:00Z good" "c0 x 2030-01-01T00:00:00Z bad"

mutated() { # <name> <sed program on a good config>
	pr "$1" main CLEAN patch
	config | sed "$2" >"$WORK/$1/blob.good"
	go "$1"
	left "$1" "$1"
}
mutated one-without '/as the rest/d'
mutated other-target 's/.develop. # as the rest/"main"/'
mutated commented-out 's/^    target-branch: "develop"/    # target-branch: "develop"/'
mutated separator 's/^version: 2/pull-request-branch-name: {separator: "-"}/'
mutated flow 's/^updates:/updates: []/'
mutated empty 'd'

pr paged main CLEAN patch
MORE=1 history paged "c2 c1 2030-01-06T00:00:00Z good"
PAGE=2 history paged "c1 x 2030-01-02T00:00:00Z good"
go paged
check "history is read back past the oldest candidate" "1" "$(count paged 'pr edit 4 -R o/r --base develop')"

pr unread main CLEAN patch
rm "$WORK/unread/history.json"
go unread
left unread "history that cannot be read"

CREATED=2030-01-01T12:00:00Z pr early main CLEAN patch
go early
left early "opened before every entry said develop"

pr pushed main CLEAN patch
moved_by pushed a-person
go pushed
left pushed "moved back to main by someone"
pr byperson develop CLEAN patch
moved_by byperson a-person
go byperson
left byperson "moved to develop by a person"
pr twice develop CLEAN patch
moved_by twice a-person "$BOT"
go twice
left twice "moved by someone before the job"
pr never develop CLEAN patch
moved_by never
go never
left never "on develop with no move recorded"

pr seen develop CLEAN patch
echo new >"$WORK/seen/age"
go seen
check "one seen for the first time is only marked" "0" "$(did seen)"

pr drafted develop CLEAN patch
jq '.isDraft = true' "$WORK/drafted/4.json" >"$WORK/drafted/x" && mv "$WORK/drafted/x" "$WORK/drafted/4.json"
go drafted
check "made a draft since the list was read" "0" "$(did drafted)"

pr unsigned develop CLEAN patch
jq '.commits[0].messageBody |= sub("\nSigned-off-by[^\n]*"; "")' "$WORK/unsigned/4.json" >"$WORK/unsigned/x" && mv "$WORK/unsigned/x" "$WORK/unsigned/4.json"
go unsigned
check "without Dependabot's sign-off it is not queued" "1 0" "$(count unsigned 'issue create') $(count unsigned enqueue)"

pr young develop CLEAN patch
echo young >"$WORK/young/age"
go young
check "one seen too recently is written down and not queued" "1 0" "$(count young 'issue create') $(count young enqueue)"

pr blind develop CLEAN patch
echo unknown >"$WORK/blind/age"
go blind
check "one that cannot be told is not queued" "0" "$(count blind enqueue)"

pr crate develop CLEAN patch
echo held >"$WORK/crate/age"
go crate
check "what the measuring holds is written down and not queued" "1 0" "$(count crate 'issue create') $(count crate enqueue)"
check "and said for what it is" "1" "$(count crate 'issue create .*changes what verifies release signatures')"
check "and it was measured against develop" "4 0123456789abcdef0123 develop" "$(cat "$WORK/crate/measured")"

for row in "major develop CLEAN major rustls" "held develop CLEAN patch sha2" "dirty develop DIRTY patch rustls"; do
	read -r name base state type dep <<<"$row"
	pr "$name" "$base" "$state" "$type" "$dep"
	go "$name"
	check "written down and not queued: $name" "1 0" "$(count "$name" 'issue create') $(count "$name" enqueue)"
done

pr wandered develop CLEAN patch
echo 9999999999999999999999999999999999999999 >"$WORK/wandered/head"
go wandered
check "a head that moved while it was judged is not queued" "0" "$(did wandered)"

pr older develop CLEAN patch
jq '.commits[0].oid = "9999999999999999999999999999999999999999"' "$WORK/older/4.json" >"$WORK/older/x" && mv "$WORK/older/x" "$WORK/older/4.json"
go older
check "commits that are not those of the judged head are not queued" "0" "$(count older enqueue)"

titled() { # <case> <title>
	pr "$1" develop CLEAN patch
	jq --arg t "$2" '.title = $t' "$WORK/$1/4.json" >"$WORK/$1/x" && mv "$WORK/$1/x" "$WORK/$1/4.json"
	go "$1"
}
refused_title() { # <case> <what>
	check "a title that $2 is written down, not queued" "1 0 0" "$(count "$1" 'issue create') $(count "$1" enqueue) $(count "$1" 'pr edit')"
}
titled twolines "$(printf 'chore: bump\n\nSigned-off-by: Up Stream <up@example.com>')"
refused_title twolines "has two lines"
titled control "$(printf 'chore:\tbump')"
refused_title control "has a control character"
titled long "$(printf '%0196d' 0)"
refused_title long "makes a subject over 200 characters"
titled fits "$(printf '%0195d' 0)"
check "one that makes 200 exactly is queued" "1" "$(count fits enqueue)"

pr reviewed develop CLEAN patch rustls "" "notes
Reviewed-by: Up Stream <up@example.com>

$SOB"
go reviewed
check "any line naming someone as by is taken out" "0 1" "$(count reviewed 'up@example.com') $(count reviewed 'pr edit 4 -R o/r --body')"

pr foreign develop CLEAN patch rustls someone
go foreign
check "a commit by someone else is not queued" "0" "$(count foreign enqueue)"

pr red develop BLOCKED patch
go red
check "checks not green: nothing is done" "0" "$(did red)"

pr inside develop CLEAN patch
QUEUED=true go inside
check "one already queued is left alone" "0" "$(did inside)"

pr refused develop CLEAN patch
touch "$WORK/refused/refuse"
go refused
check "a refused entry is written down" "1" "$(count refused 'issue create')"

echo "$pass passed, $fail failed"
printf 'DONE %s %d %d\n' "${BASH_SOURCE[0]##*/}" "$pass" "$fail"
[ "$fail" -eq 0 ]
