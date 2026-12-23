#!/usr/bin/env bash
#
# A failed scheduled run is started again once, and the second failure is written down.
# A stand-in for gh answers from files and records what it was asked to change.
#
# Requires: bash, jq.
set -euo pipefail
export LC_ALL=C

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
SCRIPT="$HERE/.github/scripts/ci/retry-scheduled.sh"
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
args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do [ "${args[i]}" != --jq ] || filter="${args[i + 1]}"; done
url=""
for a in "$@"; do case "$a" in repos/*) url="$a" ;; esac; done
case "$1 $2" in
"api "*)
	case "$url" in
	*/actions/runs/*) cat "$CASE/attempt.${url##*/}" 2>/dev/null || echo 1 ;;
	*/comments*)
		number="${url%/comments*}"
		jq -r "$filter" "$CASE/comments.${number##*/}.json" 2>/dev/null || true
		;;
	*/issues\?*) jq "$filter" "$CASE/issues.json" 2>/dev/null || true ;;
	*)
		event="${url##*event=}"
		event="${event%%&*}"
		wf="${url%/runs*}"
		[ -e "$CASE/unreadable.${wf##*/}" ] && exit 1
		if [ -e "$CASE/stale" ]; then
			rm "$CASE/stale"
			echo '{"workflow_runs":[]}'
			exit 0
		fi
		cat "$CASE/${wf##*/}.$event.json" 2>/dev/null || echo '{"workflow_runs":[]}'
		;;
	esac
	;;
"issue create" | "issue comment" | "issue reopen")
	echo "$*" | tr '\n' ' ' >>"$CASE/done"
	echo >>"$CASE/done"
	[ "$2" != create ] || echo https://github.com/o/r/issues/7
	;;
"run rerun")
	echo "$*" >>"$CASE/done"
	[ ! -e "$CASE/norerun" ]
	;;
*) echo "$*" >>"$CASE/done"; exit 1 ;;
esac
GH
chmod +x "$WORK/bin/gh"

NOW="$(date -u -d 2030-01-10T12:00:00Z +%s)"
run() { # <id> <status> <conclusion> <attempt> <created> [actor]
	printf '{"id":%s,"status":"%s","conclusion":"%s","run_attempt":%s,"created_at":"%s","html_url":"https://x/r/%s","actor":{"login":"%s"}}' \
		"$1" "$2" "$3" "$4" "$5" "$1" "${6:-someone}"
}
given() { # <case> <workflow.event> <run>...
	local dir="$WORK/$1" file="$2"
	shift 2
	mkdir -p "$dir"
	local IFS=,
	printf '{"workflow_runs":[%s]}' "$*" >"$dir/$file.json"
}
go() { # <case> <watched>
	mkdir -p "$WORK/$1"
	touch "$WORK/$1/done"
	PATH="$WORK/bin:$PATH" CASE="$WORK/$1" REPO=o/r WATCHED="$2" NOW="$NOW" RETRY_SECONDS=0 \
		bash "$SCRIPT" >"$WORK/$1/out" 2>&1 && echo 0 >"$WORK/$1/rc" || echo $? >"$WORK/$1/rc"
}
count() { grep -c -- "$2" "$WORK/$1/done" || true; }
did() { wc -l <"$WORK/$1/done" | tr -d ' '; }

T=2030-01-10T09:00:00Z
given first a.yml.schedule "$(run 1 completed failure 1 $T)"
go first a.yml:rerun
check "a first failure is started again, failed jobs only" "1" "$(count first 'run rerun 1 -R o/r --failed')"
check "a first failure opens no issue" "0" "$(count first 'issue')"

given ok a.yml.schedule "$(run 2 completed success 1 $T)" "$(run 1 completed failure 1 2030-01-10T08:00:00Z)"
go ok a.yml:rerun
check "a failure older than a success is left alone" "0" "$(did ok)"

given second a.yml.schedule "$(run 1 completed failure 2 $T)"
go second a.yml:rerun
check "a second failure opens an issue" "1" "$(count second 'issue create -R o/r --title Scheduled run failed: a.yml --label type:bug --label prio:P1')"
check "with the run written in a comment of its own" "1" "$(count second 'issue comment https://github.com/o/r/issues/7 -R o/r')"
check "a second failure is not started a third time" "0" "$(count second 'run rerun')"

given buried a.yml.schedule "$(run 3 in_progress null 1 $T)" "$(run 1 completed failure 2 2030-01-10T08:00:00Z)"
go buried a.yml:rerun
check "a second failure behind a newer run is still written down" "1" "$(count buried 'issue create')"

given hush a.yml.schedule "$(run 1 completed failure 2 $T)"
go hush a.yml:quiet
check "a workflow with its own issue gets none here" "0" "$(did hush)"

given old a.yml.schedule "$(run 1 completed failure 1 2030-01-01T09:00:00Z)"
go old a.yml:rerun
check "an old failure is left alone" "0" "$(did old)"

given cancelled a.yml.schedule "$(run 2 completed cancelled 1 $T)" "$(run 1 completed success 1 2030-01-10T08:00:00Z)"
go cancelled a.yml:rerun
check "a cancelled run is not a failure" "0" "$(did cancelled)"

given unordered a.yml.schedule "$(run 1 completed failure 1 2030-01-10T08:00:00Z)" "$(run 2 completed success 1 $T)"
go unordered a.yml:rerun
check "the newest run is found wherever the page puts it" "0" "$(did unordered)"

given noruner a.yml.schedule "$(run 1 completed startup_failure 1 2030-01-10T01:00:00Z)"
touch "$WORK/noruner/norerun"
go noruner a.yml:rerun
check "a run that cannot be started again for hours is written down" "1" "$(count noruner 'issue create')"
check "and the whole run is never asked for" "1" "$(count noruner 'run rerun')"

given blip a.yml.schedule "$(run 1 completed failure 1 $T)"
touch "$WORK/blip/norerun"
go blip a.yml:rerun
check "a passing error writes nothing and fails the pass" "0 1" "$(count blip 'issue') $(cat "$WORK/blip/rc")"

given stale a.yml.schedule "$(run 1 completed failure 1 $T)"
touch "$WORK/stale/stale"
go stale a.yml:rerun
check "an empty listing is read again" "1" "$(count stale 'run rerun 1')"

given already a.yml.schedule "$(run 1 completed failure 1 $T)"
echo 2 >"$WORK/already/attempt.1"
go already a.yml:rerun
check "a stale listing cannot start a second attempt again" "0" "$(did already)"

BOT='github-actions[bot]'
MARK='<!-- retry-scheduled: https://x/r/'
issue() { # <case> <state> <author> <created> <run in the body, or none>
	local body="text"
	[ "$5" = none ] || body="text
$MARK$5 -->"
	jq -n --arg s "$2" --arg a "$3" --arg c "$4" --arg b "$body" \
		'[{number:7,title:"Scheduled run failed: a.yml",state:$s,user:{login:$a},created_at:$c,body:$b}]' >"$WORK/$1/issues.json"
}
comment() { # <case> <author> <created> <body>
	jq -n --arg a "$2" --arg c "$3" --arg b "$4" --arg u "${5:-$3}" \
		'[{user:{login:$a},created_at:$c,updated_at:$u,body:$b}]' >"$WORK/$1/comments.7.json"
}
OLD=2030-01-01T00:00:00Z
NEWS=2030-01-10T11:00:00Z
second() { given "$1" a.yml.schedule "$(run 5 completed failure 2 $T)"; }

second closed
issue closed closed "$BOT" $OLD 1
go closed a.yml:rerun
check "a closed issue is reopened and commented, not doubled" "1 1 0" "$(count closed 'issue reopen 7') $(count closed 'issue comment 7') $(count closed 'issue create')"

second known
issue known closed "$BOT" $OLD 1
comment known "$BOT" $OLD "${MARK}5 -->"
go known a.yml:rerun
check "a run the bot wrote down is not written twice, closed or not" "0" "$(did known)"

second incomment
issue incomment open "$BOT" $OLD 1
comment incomment "$BOT" $OLD "${MARK}5 -->"
go incomment a.yml:rerun
check "a run the bot wrote in a comment counts too" "0" "$(did incomment)"

second bodyedit
issue bodyedit open "$BOT" $OLD 5
go bodyedit a.yml:rerun
check "a marker put into the body hides nothing" "1" "$(count bodyedit 'issue comment 7')"

second reworked
issue reworked open "$BOT" $OLD 1
comment reworked "$BOT" $OLD "${MARK}5 -->" $NEWS
go reworked a.yml:rerun
check "nor does a comment of the bot that was edited" "1" "$(count reworked 'issue comment 7')"
check "and the pass ends well with nothing to trust" "0" "$(cat "$WORK/reworked/rc")"

second forged
issue forged open "$BOT" $OLD 1
comment forged outsider $OLD "${MARK}5 -->"
go forged a.yml:rerun
check "the marker written by someone else counts for nothing" "1" "$(count forged 'issue comment 7')"

second chatter
issue chatter closed "$BOT" $OLD 1
comment chatter outsider $NEWS "any news?"
go chatter a.yml:rerun
check "someone else's news does not hide the failure" "1 1" "$(count chatter 'issue reopen 7') $(count chatter 'issue comment 7')"

second busy
issue busy closed "$BOT" $OLD 1
comment busy "$BOT" $NEWS "${MARK}4 -->"
go busy a.yml:rerun
check "the bot wrote in the last day: reopened, no comment" "1 0" "$(count busy 'issue reopen 7') $(count busy 'issue comment')"

second foreign
issue foreign open outsider $OLD 5
go foreign a.yml:rerun
check "an issue of the same title by someone else is not the report" "1" "$(count foreign 'issue create')"

second unmarked
issue unmarked open "$BOT" $OLD none
go unmarked a.yml:rerun
check "nor is one of the bot without the marker" "1" "$(count unmarked 'issue create')"

given pub p.yml.schedule "$(run 1 completed failure 1 $T)"
go pub p.yml:report
check "a publication is written down at its first failure" "1" "$(count pub 'issue create -R o/r --title Scheduled run failed: p.yml')"
check "and nothing is started" "0 0" "$(count pub 'run rerun') $(count pub 'workflow run')"
check "with the marker of the run in the issue and in its comment" "2" "$(count pub '<!-- retry-scheduled: https://x/r/1 -->')"

given mended p.yml.schedule "$(run 2 completed success 1 $T)" "$(run 1 completed failure 1 2030-01-10T08:00:00Z)"
go mended p.yml:report
check "a publication that passed since is left alone" "0" "$(did mended)"

given behind p.yml.schedule "$(run 2 in_progress null 1 $T)" "$(run 1 completed failure 1 2030-01-10T08:00:00Z)"
go behind p.yml:report
check "a failed publication behind a running one is written down" "1" "$(count behind 'issue create')"

given unread b.yml.schedule "$(run 1 completed failure 1 $T)"
touch "$WORK/unread/unreadable.a.yml"
go unread 'a.yml:rerun b.yml:rerun'
check "a workflow that cannot be read fails the pass" "1" "$(cat "$WORK/unread/rc")"
check "and the others are still handled" "1" "$(count unread 'run rerun 1')"

given bad a.yml.schedule
go bad a.yml:again
check "an unknown mode is an error" "1" "$(cat "$WORK/bad/rc")"

# A history long enough that `cut` is still writing when `grep` has matched the first line. A
# pipeline into `grep -q` under pipefail then fails with SIGPIPE and the run is written again.
second bigcomments
issue bigcomments open "$BOT" $OLD 1
jq -n --arg a "$BOT" --arg c "$OLD" --arg m "$MARK" \
	'[range(0; 20000) | {user: {login: $a}, created_at: $c, updated_at: $c, body: (if . == 0 then $m + "5 -->" else $m + "r\(.) -->" end)}]' \
	>"$WORK/bigcomments/comments.7.json"
go bigcomments a.yml:rerun
check "a long history whose first line matches is still already reported" "0" "$(did bigcomments)"

# The job's `if:` is read from the real workflow file and pinned: the whole expression, and each
# condition on its own, so that a change to one of them names the condition it moved.
WF="$HERE/.github/workflows/scheduled-retry.yml"
GUARD="$(python3 -c 'import sys, yaml; s = yaml.safe_load(open(sys.argv[1])); print(" ".join(s["jobs"]["retry"]["if"].split()))' "$WF")"
WANT="\${{ github.event.repository.default_branch != '' && github.ref == format('refs/heads/{0}', github.event.repository.default_branch) && (github.event_name != 'workflow_run' || (github.event.workflow_run.event == 'schedule' && github.event.workflow_run.head_branch == github.event.repository.default_branch && github.event.workflow_run.head_repository.full_name == github.repository && (github.event.workflow_run.conclusion == 'failure' || github.event.workflow_run.conclusion == 'timed_out' || github.event.workflow_run.conclusion == 'startup_failure'))) }}"
check "the job guard is exactly the one pinned here" "$WANT" "$GUARD"
has() { case "$GUARD" in *"$1"*) echo yes ;; *) echo no ;; esac; }
check "a schedule or a manual run needs the default branch of its own ref" "yes" "$(has "github.ref == format('refs/heads/{0}', github.event.repository.default_branch)")"
check "an empty default branch stops every event" "yes" "$(has "github.event.repository.default_branch != ''")"
check "a workflow_run must come from a schedule run" "yes" "$(has "github.event.workflow_run.event == 'schedule'")"
check "a workflow_run must come from the default branch" "yes" "$(has "github.event.workflow_run.head_branch == github.event.repository.default_branch")"
check "a workflow_run must come from this repository" "yes" "$(has "github.event.workflow_run.head_repository.full_name == github.repository")"
check "a workflow_run must have ended as a failure" "yes" "$(has "github.event.workflow_run.conclusion == 'failure'")"
check "a cancelled workflow_run is not a failure" "no" "$(has "conclusion != 'success'")"

echo "$pass passed, $fail failed"
printf 'DONE %s %d %d\n' "${BASH_SOURCE[0]##*/}" "$pass" "$fail"
[ "$fail" -eq 0 ]
