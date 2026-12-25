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
printf '#!/usr/bin/env bash\necho "$*" >"$CASE/measured"\necho "${GH_TOKEN:-none}" >"$CASE/measured-token"\ncat "$CASE/age" 2>/dev/null || echo ready\n' >"$WORK/under/first-seen.sh"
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
# Every call is logged with the token it carries: the job's own token writes the issue, the app's the pull request.
{ printf 'token=%s ' "${GH_TOKEN:-none}"; printf '%s ' "$@"; printf '\n'; } >>"$CASE/calls"
# A case that names a call to fail: its first two words, as in "pr view".
if [ -e "$CASE/fail" ] && [ "$1 $2" = "$(cat "$CASE/fail")" ]; then exit 1; fi
case "$1 $2" in
"pr list") cat "$CASE/list.json" ;;
"pr view") cat "$CASE/$3.json" ;;
"pr edit") echo "$*" | tr '\n' ' ' >>"$CASE/done" && echo >>"$CASE/done" ;;
"pr close") echo "$*" | tr '\n' ' ' >>"$CASE/done" && echo >>"$CASE/done" ;;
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
	*/pulls/[0-9]*/commits*) jq -r "$filter" "$CASE/rest-commits.json" ;;
	*/pulls/[0-9]*) jq --arg h "$(cat "$CASE/head" 2>/dev/null || echo 0123456789abcdef0123)" '. + {head:{sha:$h}}' "$CASE/rest-pull.json" | jq -r "$filter" ;;
	*/issues/[0-9]*/events*) jq -r "$filter" "$CASE/events.json" ;;
	*/git/trees/*) t="${url##*/}"; t="${t%%\?*}"; jq -r "$filter" "$CASE/tree.$t" ;;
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
	# The actor as GitHub gives it: "app-bot" is the app that retargets, any other name is that account.
	jq -n --args '[$ARGS.positional[] | (if . == "app-bot" then {id:373168282,login:"glyndor-podup-bot[bot]",type:"Bot"}
		elif . == "github-actions[bot]" then {id:41898282,login:.,type:"Bot"} else {id:7,login:.,type:"User"} end)
		| {event:"base_ref_changed",actor:.}]' "$@" >"$dir/events.json"
}
BOT='github-actions[bot]'
# The merge commit GitHub computes for the pull request, and the tree it has: the same as develop's when
# develop already has the update (the case plants that), another one otherwise.
MERGE=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
tree() { # <file> <blob hash>: a listing of one plain file, as the trees API gives it
	jq -n --arg s "$2" '{truncated:false,tree:[{path:"Cargo.lock",mode:"100644",type:"blob",sha:$s}]}' >"$1"
}
pr() { # <case> <base> <state> <update type> [dependency] [author] [body]
	mkdir -p "$WORK/$1"
	jq -n --arg b "$2" \
		'[{number:4,author:{login:"app/dependabot"},isDraft:false,isCrossRepository:false,baseRefName:$b}]' >"$WORK/$1/list.json"
	jq -n --arg b "$2" --arg s "$3" --arg body "${7:-text}" --arg a "${6:-dependabot[bot]}" \
		--arg m "$(printf -- '- dependency-name: %s\n  update-type: version-update:semver-%s\n\n%s' "${5:-rustls}" "$4" "$SOB")" \
		--arg h "${HEAD_REF:-dependabot/cargo/fuzz/cargo-1}" --arg c "${CREATED:-2030-01-05T00:00:00Z}" --arg k "$MERGE" \
		'{number:4,title:"chore: Bump rustls from 0.1.0 to 0.1.1",body:$body,author:{login:"app/dependabot"},isDraft:false,isCrossRepository:false,createdAt:$c,
		  baseRefName:$b,headRefName:$h,headRefOid:"0123456789abcdef0123",mergeStateStatus:$s,changedFiles:1,
		  potentialMergeCommit:{oid:$k},
		  commits:[{oid:"0123456789abcdef0123",messageBody:$m,authors:[{login:$a}]}]}' >"$WORK/$1/4.json"
	# The numeric id of the author, as GitHub's REST answers give it: Dependabot's, or another account's.
	local id=49699333
	[ "$(jq -r '.commits[0].authors[0].login' "$WORK/$1/4.json")" = "dependabot[bot]" ] || id=1
	jq -n --argjson id "$id" '[{sha:"0123456789abcdef0123",author:{id:$id},committer:{login:"web-flow"},commit:{verification:{verified:true}}}]' >"$WORK/$1/rest-commits.json"
	jq -n '{user:{id:49699333,type:"Bot",login:"dependabot[bot]"}}' >"$WORK/$1/rest-pull.json"
	tree "$WORK/$1/tree.develop" 1111111111111111111111111111111111111111
	tree "$WORK/$1/tree.$MERGE" 2222222222222222222222222222222222222222
	history "$1" "c2 c1 2030-01-03T00:00:00Z good" "c1 c0 2030-01-02T00:00:00Z good" "c0 x 2030-01-01T00:00:00Z bad"
	if [ "$2" = develop ]; then moved_by "$1" app-bot; else moved_by "$1"; fi
}
go() { # <case>: the exit status is kept in the case's rc
	touch "$WORK/$1/done"
	rc=0
	PATH="$WORK/bin:$PATH" CASE="$WORK/$1" REPO=o/r HOLD_DEPS="ed25519-dalek sha2" \
		GH_TOKEN=app-token ISSUE_TOKEN=job-token bash "$SCRIPT" >"$WORK/$1/out" 2>&1 || rc=$?
	echo "$rc" >"$WORK/$1/rc"
}
count() { grep -c -- "$2" "$WORK/$1/done" || true; }
# The calls that write or read the issue of what waits, with the token each one carries.
issue_calls() { grep -E 'issue (create|comment|reopen)|/issues\?' "$WORK/$1/calls" 2>/dev/null || true; }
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
pr gha develop CLEAN patch
moved_by gha "$BOT"
go gha
left gha "moved to develop by github-actions, not by the app"
# The login of the app with another numeric id is another account: the id is what is compared.
pr spoofed develop CLEAN patch
jq -n '[{event:"base_ref_changed",actor:{id:1,login:"glyndor-podup-bot[bot]",type:"Bot"}}]' >"$WORK/spoofed/events.json"
go spoofed
left spoofed "moved to develop by an account that has the app's login and another id"
pr appthenperson develop CLEAN patch
jq -n '[{event:"base_ref_changed",actor:{id:373168282,login:"glyndor-podup-bot[bot]",type:"Bot"}},{event:"base_ref_changed",actor:{id:7,login:"octocat",type:"User"}}]' >"$WORK/appthenperson/events.json"
go appthenperson
left appthenperson "moved to develop by the app and then by a person"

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
titled twolines "$(printf 'Bump up from 1 to 2\n\nSigned-off-by: Up Stream <up@example.com>')"
refused_title twolines "has two lines"
titled control "$(printf 'Bump rustls\tfrom 1 to 2')"
refused_title control "has a control character"
titled long "$(printf 'chore: Bump %s from 1 to 2' "$(printf '%0172d' 0)")"
refused_title long "makes a subject over 200 characters"
titled fits "$(printf 'chore: Bump %s from 1 to 2' "$(printf '%0171d' 0)")"
check "one that makes 200 exactly is queued" "1" "$(count fits enqueue)"
# The title is written into main's history, so only the title Dependabot gives is taken; the rest waits.
# shellcheck disable=SC2016 # the title is a literal: it must reach the script unexpanded
titled injected 'chore: Bump x$(touch <dir>/pwned) `touch <dir>/pwned2` from 1 to 2'
refused_title injected "is not the title Dependabot gives"
# The titles Dependabot writes for this repository: each one is queued, and the forms around them are refused.
n=0
# shellcheck disable=SC2016 # the backticks of a digest are part of the title
for title in \
	'chore: Bump library/alpine from `6944791` to `deacde4` in /bench/scenarios/build' \
	'chore: Bump libc from 0.2.191 to 0.2.192 in /bench/timeit in the bench-timeit-crate group' \
	'chore: Bump the cargo-patch-and-minor group across 1 directory with 6 updates' \
	'chore: Bump cryptography from 50.0.2 to 51.0.1 in /.github/scripts/release in the release-signing group' \
	'chore: Bump the cargo-patch-and-minor group with 4 updates' \
	'chore: Bump windows-sys from 0.61.2 to 0.101.0 in the cargo-major group across 1 directory' \
	'chore: Bump bytes from 1.12.1 to 1.12.2 in /fuzz in the fuzz-crate group' \
	'chore: Bump ureq from 3.5.1 to 3.5.2 in the cargo-patch-and-minor group' \
	'chore(deps): Bump libc from 0.2.191 to 0.2.192' \
	'chore(deps-dev): bump the dev group with 2 updates'; do
	n=$((n + 1))
	titled "real$n" "$title"
	check "a title Dependabot gives is queued: $title" "1" "$(count "real$n" enqueue)"
done
titled newline "$(printf 'chore: Bump libc from 0.2.191 to 0.2.192\n\nSigned-off-by: Up Stream <up@example.com>')"
refused_title newline "has a line break"
# shellcheck disable=SC2016 # the title is a literal: it must reach the script unexpanded
titled subst 'chore: Bump libc$(touch <dir>/pwned) from 0.2.191 to 0.2.192 in /bench/timeit'
refused_title subst "has a substitution in its name"
titled sentence 'chore: Bump libc from 0.2.191 to 0.2.192 in /bench/timeit. Thanks, bye'
refused_title sentence "has a sentence after it"
titled other-prefix 'fix: Bump libc from 0.2.191 to 0.2.192 in /bench/timeit'
refused_title other-prefix "has another prefix"
titled empty-name 'chore: Bump  from 0.2.191 to 0.2.192'
refused_title empty-name "has an empty name"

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

# The issue of what waits, and the mark of first seen, are written with the job's own token: the app
# holds no issues permission, and the Actions bot is the author the next pass looks for.
check "the issue of what waits is created with the job's token" "1" "$(grep -c '^token=job-token issue create' "$WORK/crate/calls")"
check "and its comment is written with the job's token" "1" "$(grep -c '^token=job-token issue comment' "$WORK/crate/calls")"
check "no call that reads or writes the issue carries the app's token" "0" "$(issue_calls crate | grep -cv '^token=job-token ' || true)"
check "the mark of first seen is written with the job's token" "job-token" "$(cat "$WORK/crate/measured-token")"
# Without the job's token the pass stops before it calls GitHub, and says which variable is missing.
pr notoken develop CLEAN patch
rc=0
PATH="$WORK/bin:$PATH" CASE="$WORK/notoken" REPO=o/r GH_TOKEN=app-token ISSUE_TOKEN='' bash "$SCRIPT" >"$WORK/notoken/out" 2>&1 || rc=$?
check "a pass without the job's token is refused" "1" "$([ "$rc" -ne 0 ] && echo 1 || echo 0)"
check "and says that ISSUE_TOKEN is required" "1" "$(grep -c 'ISSUE_TOKEN' "$WORK/notoken/out")"
check "and calls GitHub for nothing" "0" "$(cat "$WORK/notoken/calls" 2>/dev/null | grep -c . || true)"
check "and says it in one ::error:: line" "1" "$(grep -c '^::error::' "$WORK/notoken/out")"

# The pull requests are asked for by their author, and a list cut short at a hundred is said so.
check "the open pull requests are asked for by Dependabot as their author" "1" "$(grep -c 'pr list .*--search author:app/dependabot' "$WORK/crate/calls")"
mkdir -p "$WORK/cut"
jq -n '[range(100) | {number:(. + 10), author:{login:"app/dependabot"}, isDraft:true, isCrossRepository:false, baseRefName:"main", createdAt:"2030-01-05T00:00:00Z"}]' >"$WORK/cut/list.json"
go cut
check "a list of a hundred is said to be cut short, and written down" "1 1 0" "$(count cut 'issue create') $(count cut 'cut short') $(count cut enqueue)"

# One entry a pass: the second ready one is said to wait for the next pass, not skipped in silence.
pr two develop CLEAN patch
jq '.number = 5' "$WORK/two/4.json" >"$WORK/two/5.json"
jq '. + [.[0] | .number = 5]' "$WORK/two/list.json" >"$WORK/two/x" && mv "$WORK/two/x" "$WORK/two/list.json"
go two
check "the first ready one is queued" "1" "$(count two enqueue)"
check "the second is said to be queued on the next pass" "1" "$(grep -c 'dependabot-queue: #5 is queued on the next pass' "$WORK/two/out")"

# Table B of the cases: a security update is queued with the app's token for every pull request call, the
# events and the issue carry the job's token, and each refusal says its reason.
pr s01 develop CLEAN patch
go s01
check "s-01: a Dependabot security update is queued and the pass exits 0" "0 1" "$(cat "$WORK/s01/rc") $(count s01 enqueue)"
check "s-01: the sign-off is written by the app's token" "1" "$(grep -c '^token=app-token pr edit 4 -R o/r --body' "$WORK/s01/calls")"
check "s-01: the queue entry is written by the app's token" "1" "$(grep -c '^token=app-token api graphql .*enqueuePullRequest' "$WORK/s01/calls")"
check "s-01: and no issue is written" "0" "$(issue_calls s01 | grep -c . || true)"
check "s-03: every read of a pull request carries the app's token" "0" "$(grep -E '^token=[^ ]+ (pr (view|list)|api (--paginate )?repos/o/r/pulls)' "$WORK/s01/calls" | grep -cv '^token=app-token ' || true)"
check "s-04: the base-ref events are read with the job's token" "1" "$(grep -c '^token=job-token api --paginate repos/o/r/issues/4/events' "$WORK/s01/calls")"

pr s06 develop CLEAN patch
jq '.user.id = 1' "$WORK/s06/rest-pull.json" >"$WORK/s06/x" && mv "$WORK/s06/x" "$WORK/s06/rest-pull.json"
go s06
check "s-06: an author id that is not Dependabot's exits 0" "0" "$(cat "$WORK/s06/rc")"
check "s-06: and nothing on the pull request is touched" "0 0" "$(count s06 'pr edit\|pr close') $(count s06 enqueue)"
check "s-06: the issue says it cannot be shown to be a security update" "1" "$(grep -c '^token=job-token issue create.*cannot be shown to be a security update' "$WORK/s06/calls")"

pr s08 develop CLEAN patch rustls someone
go s08
check "s-08: a commit by another author is not queued" "0" "$(count s08 enqueue)"
check "s-08: and the issue says not-only-dependabot" "1" "$(grep -c '^token=job-token issue create.*not-only-dependabot' "$WORK/s08/calls")"

pr s09 develop CLEAN patch
cp "$WORK/s09/tree.develop" "$WORK/s09/tree.$MERGE"
go s09
check "s-09: a merge that changes nothing is closed with the comment" "1" "$(count s09 'pr close 4 -R o/r --comment develop already has this update')"
check "s-09: and it is not queued and writes no issue" "0 0" "$(count s09 enqueue) $(issue_calls s09 | grep -c . || true)"

pr s10 develop CLEAN patch
go s10
check "s-10: a merge that changes something is queued and not closed" "1 0" "$(count s10 enqueue) $(count s10 'pr close')"

pr s11 develop DIRTY patch
jq '.potentialMergeCommit = null' "$WORK/s11/4.json" >"$WORK/s11/x" && mv "$WORK/s11/x" "$WORK/s11/4.json"
go s11
check "s-11: a merge that cannot be computed is neither closed nor queued" "0 0" "$(count s11 'pr close') $(count s11 enqueue)"
check "s-11: and the issue says it conflicts with develop" "1" "$(grep -c '^token=job-token issue create.*it conflicts with develop' "$WORK/s11/calls")"

pr s12 develop CLEAN patch
echo "pr view" >"$WORK/s12/fail"
go s12
check "s-12: a call that fails ends the pass with exit 1" "1" "$(cat "$WORK/s12/rc")"
check "s-12: and says it in exactly one ::error:: line" "1" "$(grep -c '^::error::' "$WORK/s12/out")"

echo "$pass passed, $fail failed"
printf 'DONE %s %d %d\n' "${BASH_SOURCE[0]##*/}" "$pass" "$fail"
[ "$fail" -eq 0 ]
