#!/usr/bin/env bash
#
# Start a failed scheduled run again once, and open an issue when the second attempt fails too.
#
# The answer comes from the run history of this repository and from nothing the caller passes, so
# the run that wakes this script cannot steer it: a finished scheduled run and the sweep on the
# clock ask the same questions and get the same answers.
#
# Usage: WATCHED="audit.yml:rerun publish.yml:report" retry-scheduled.sh
#
# WATCHED is a list of <workflow file>:<mode>:
#   rerun   run the failed jobs of the same run again; an issue when that attempt fails. The only
#           record of the retry is the attempt number GitHub keeps: at attempt 1 and never after.
#   quiet   the same, without an issue: the workflow opens its own.
#   report  for a workflow that must not run twice (it publishes): never started again; an issue at
#           its first failure, and its next scheduled run is the retry.
# Nothing here starts a new run.
#
# Of the issues, only the comments this repository's Actions bot wrote, and nobody edited since,
# say what was already reported: nothing anyone else writes, edits or closes can hide a new failure.
#
# Environment: GH_TOKEN and REPO. LABELS (comma separated) for the issues, MAX_AGE_HOURS (48),
# NOW (epoch seconds), RETRY_SECONDS (20) between the three reads of a listing that came back
# empty, and STUCK_HOURS (8).
set -euo pipefail
export LC_ALL=C

: "${REPO:?REPO is required}"
: "${WATCHED:?WATCHED is required}"
LABELS="${LABELS:-type:bug,prio:P1}"
MAX_AGE_HOURS="${MAX_AGE_HOURS:-48}"
NOW="${NOW:-$(date -u +%s)}"
RETRY_SECONDS="${RETRY_SECONDS:-20}"
STUCK_HOURS="${STUCK_HOURS:-8}"
BRANCH=main
BOT="github-actions[bot]"
MARK="<!-- retry-scheduled: "

say() { printf 'retry-scheduled: %s\n' "$*"; }
failed() { case "$1" in failure | timed_out | startup_failure) return 0 ;; *) return 1 ;; esac; }
recent() { [ $((NOW - $(date -u -d "$1" +%s))) -le $((MAX_AGE_HOURS * 3600)) ]; }

# The runs of one workflow on main for one event inside the window, newest first. The listing has
# come back stale or out of order before (see reusable-schedule-freshness.yml), so it is asked for a
# window of creation dates, ordered here, and read again twice when it is empty or fails. A cancelled
# or skipped run says nothing either way and is left out.
runs() { # <workflow> <event>
	local since attempt out=""
	since="$(date -u -d "@$((NOW - MAX_AGE_HOURS * 3600))" +%Y-%m-%dT%H:%M:%SZ)"
	for attempt in 1 2 3; do
		out="$(gh api "repos/${REPO}/actions/workflows/$1/runs?branch=${BRANCH}&event=$2&created=%3E%3D${since}&per_page=100" |
			jq -c '[.workflow_runs[] | select(.conclusion != "cancelled" and .conclusion != "skipped")]
				| sort_by(.created_at) | reverse')" || out=""
		if [ -n "$out" ] && [ "$out" != "[]" ]; then break; fi
		[ "$attempt" = 3 ] || sleep "$RETRY_SECONDS"
	done
	[ -n "$out" ] || return 1
	printf '%s\n' "$out"
}

# "<when> <marker line>" for every marker line of a comment.
marked='(.body // "") | split("\n")[] | sub("\r$"; "") | select(startswith("<!-- retry-scheduled: "))'

report() { # <workflow> <run url> <what happened>
	local title="Scheduled run failed: $1" line="${MARK}$2 -->" body label
	local issues issue number history url last
	body="$3 $2"$'\n\n'"$line"
	issues="$(gh api --paginate "repos/${REPO}/issues?state=all&creator=github-actions%5Bbot%5D&per_page=100" \
		--jq '.[] | select(.pull_request == null)' | jq -cs .)"
	issue="$(jq -c --arg t "$title" --arg b "$BOT" --arg m "$MARK" '[.[] | select(.title == $t and .user.login == $b
		and ((.body // "") | contains($m)))] | max_by(.number) // empty' <<<"$issues")"
	if [ -z "$issue" ]; then
		local -a flags=()
		local IFS=,
		for label in $LABELS; do flags+=(--label "$label"); done
		url="$(gh issue create -R "$REPO" --title "$title" "${flags[@]}" --body "$body")"
		# Anyone with write access can edit the body, so what was reported is kept in a comment.
		gh issue comment "$url" -R "$REPO" --body "$body" >/dev/null
		say "$1: issue opened"
		return 0
	fi
	number="$(jq -r .number <<<"$issue")"
	# An edited comment is no longer only the bot's text.
	history="$(gh api --paginate "repos/${REPO}/issues/$number/comments?per_page=100" \
		--jq ".[] | select(.user.login == \"$BOT\" and .updated_at == .created_at) | .created_at as \$c | $marked | \"\(\$c) \(.)\"")"
	if grep -qxF -- "$line" < <(cut -d' ' -f2- <<<"$history"); then
		say "$1: $2 is already reported"
		return 0
	fi
	# A failure nobody has been told about reopens the issue, however it was closed.
	[ "$(jq -r .state <<<"$issue")" = open ] || gh issue reopen "$number" -R "$REPO" >/dev/null
	last="$(cut -d' ' -f1 <<<"$history" | { grep . || true; } | LC_ALL=C sort | tail -n 1)"
	if [ -n "$last" ] && [ $((NOW - $(date -u -d "$last" +%s))) -lt 86400 ]; then
		say "$1: issue #$number was written in the last day, no comment"
		return 0
	fi
	gh issue comment "$number" -R "$REPO" --body "$body" >/dev/null
	say "$1: commented on #$number"
}

# The newest failure since the last success with at least this attempt, as "<created> <url>".
failure() { # <runs json> <lowest attempt>
	jq -r --argjson a "$2" '. as $r | (map(.conclusion == "success") | index(true)) as $ok
		| [$r[:($ok // length)][] | select(.run_attempt >= $a and (.conclusion | IN("failure", "timed_out", "startup_failure")))][0]
		| if . == null then empty else "\(.created_at) \(.html_url)" end' <<<"$1"
}

report_first() { # <workflow> <runs json>
	local first
	first="$(failure "$2" 1)"
	[ -n "$first" ] && recent "${first%% *}" || return 0
	report "$1" "${first#* }" "The scheduled run of $1 failed. It is not started again; its next scheduled run is the retry:"
}

rerun_once() { # <workflow> <mode> <runs json>
	local wf="$1" mode="$2" list="$3" second id conclusion status attempt created url
	second="$(failure "$list" 2)"
	if [ -n "$second" ] && [ "$mode" != quiet ] && recent "${second%% *}"; then
		report "$wf" "${second#* }" "The scheduled run of $wf failed, and so did the second attempt:"
	fi
	read -r id status conclusion attempt created url < <(jq -r '.[0]
		| if . == null then "- - - - - -" else "\(.id) \(.status) \(.conclusion) \(.run_attempt) \(.created_at) \(.html_url)" end' <<<"$list")
	[ "$status" = completed ] && failed "$conclusion" || return 0
	[ "$attempt" = 1 ] && recent "$created" || return 0
	# The listing may be stale, so the run itself is asked before anything is started. It must still
	# be a first-attempt scheduled run of this repository on the default branch: the listing's filters
	# are a convenience, this is the gate.
	live="$(gh api "repos/${REPO}/actions/runs/$id" \
		--jq '[(.run_attempt // 0), (.event // ""), (.head_branch // ""), (.head_repository.full_name // "")] | join(" ")')" || return 0
	if [ "$live" != "1 schedule $BRANCH $REPO" ]; then
		say "$wf: run $id no longer matches the scheduled run of $BRANCH; not started again"
		return 0
	fi
	# The failed jobs and the jobs that depend on them run again; the others keep their result. A
	# workflow that publishes is not started again at all (mode `report`).
	if gh run rerun "$id" -R "$REPO" --failed; then
		say "$wf: run $id started again"
		return 0
	fi
	say "$wf: run $id could not be started again"
	# A passing error of GitHub is tried again by the next pass; one that lasts is written down.
	[ $((NOW - $(date -u -d "$created" +%s))) -ge $((STUCK_HOURS * 3600)) ] || return 1
	[ "$mode" = quiet ] || report "$wf" "$url" "The scheduled run of $wf failed and could not be started again:"
}

one() { # <entry>
	local wf mode list
	IFS=: read -r wf mode <<<"$1"
	list="$(runs "$wf" schedule)"
	case "$mode" in
	rerun | quiet) rerun_once "$wf" "$mode" "$list" ;;
	report) report_first "$wf" "$list" ;;
	*)
		echo "::error::unknown mode '$mode' for $wf" >&2
		return 1
		;;
	esac
}

rc=0
for entry in $WATCHED; do
	# Run apart, so that one workflow that cannot be read does not hide the others.
	set +e
	(set -e; one "$entry")
	status=$?
	set -e
	if [ "$status" -ne 0 ]; then
		echo "::error::$entry was not handled" >&2
		rc=1
	fi
done
exit "$rc"
