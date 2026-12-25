#!/usr/bin/env bash
#
# Carry a Dependabot security update to develop. Dependabot opens it against main, which takes only
# the release pull request, so it is retargeted to develop and, once it is Dependabot's alone, a patch
# or a minor, green and not a change to what verifies release signatures, put in the merge queue.
# What cannot go is written in one issue. Version updates are not touched.
#
# A security update is told apart by dates and names Dependabot and git recorded, never by any text.
# Every version update of dependabot.yml goes to develop from T on, the date on main of the commit
# since which every one of its entries has said so: a pull request Dependabot opened after T against
# main, with no /develop/ in its head, is a security update. Nobody else may have moved its base.
# What cannot be shown so waits for a person. Like everything, it is queued only when first-seen.sh
# says it has been seen for seven days.
#
# Nothing of the pull request is checked out or run: its data is read through the API. The level, the
# files and the sign-off are those of one head; first-seen.sh reads the files by that hash, the head is
# asked again before it is queued, and the queue is given that hash.
#
# Environment: GH_TOKEN (the app's token: every read and write about a pull request), ISSUE_TOKEN (the job's own
# token: the events that say who moved a base, the issue of what waits, and the mark that first-seen.sh writes,
# which GitHub records as the Actions bot) and REPO. HOLD_PATHS (path prefixes) and HOLD_DEPS (dependency names),
# separated by spaces, that a person merges.
set -Eeuo pipefail
export LC_ALL=C

# The numeric id of Dependabot's account, measured on 2026-12-25 on pull request 2811 of this repository: the
# REST answers of the pull request and of its Dependabot commit give it, and the views of gh print no id.
DEPENDABOT_ID="49699333"
HOLD_PATHS="${HOLD_PATHS:-}"
HOLD_DEPS="${HOLD_DEPS:-}"
TITLE_ISSUE="Dependabot security updates are waiting for a person"
BOT="github-actions[bot]"
# The app that retargets a base, read from GitHub's REST answer of the event's actor: the numeric id, the login and the
# type are all compared, and no repository variable names it.
APP_BOT_ID="373168282"
APP_LOGIN="glyndor-podup-bot[bot]"
SEEN="$(dirname "${BASH_SOURCE[0]}")/first-seen.sh"
export HOLD_DEPS HOLD_PATHS

# One line says a failed pass, and no second line follows it: the first failure writes the flag, and every
# later exit of the same pass, in a subshell or not, sees it and stays quiet.
errflag="$(mktemp)"
trap 'rm -f "$errflag"' EXIT
# shellcheck disable=SC2154 # rc is assigned inside the trap
trap 'rc=$?; [ -s "$errflag" ] || echo "::error::dependabot-queue: the command at line $LINENO failed (exit $rc)" >&2; echo 1 >"$errflag"; exit $rc' ERR
die() { # <message>
	[ -s "$errflag" ] || echo "::error::dependabot-queue: $*" >&2
	echo 1 >"$errflag"
	exit 1
}
for name in REPO GH_TOKEN ISSUE_TOKEN; do
	[ -n "${!name:-}" ] || die "$name is required"
done

# Every call to GitHub has a deadline, so a hanging one cannot use up the time of the job.
# shellcheck disable=SC2032,SC2033 # timeout runs the program, not this function, which is meant
gh() { timeout "${GH_TIMEOUT:-60}" gh "$@"; }
# The events that say who moved a base, and the issue of what waits for a person, are read and written with the
# job's own token: the app holds no permission on issues.
# shellcheck disable=SC2032,SC2033 # timeout runs the program, not this function, which is meant
issue_gh() { GH_TOKEN="$ISSUE_TOKEN" timeout "${GH_TIMEOUT:-60}" gh "$@"; }

say() { printf 'dependabot-queue: %s\n' "$*"; }

# The titles Dependabot writes here: every entry of dependabot.yml carries the prefix chore, so "chore: Bump <name>
# from <a> to <b>", optionally "in /<directory>" and "in the <group> group" (with "across <n> directory" after it),
# or "chore: Bump the <group> group [across <n> directories] with <n> updates". A digest may be in backticks.
# Anything else waits for a person.
# shellcheck disable=SC2016 # a regular expression: nothing in it expands
TITLE_RE='^chore(\((deps|deps-dev)\))?: [Bb]ump ([A-Za-z0-9._/@+-]+ from (`[A-Za-z0-9._/@+-]+`|[A-Za-z0-9._/@+-]+) to (`[A-Za-z0-9._/@+-]+`|[A-Za-z0-9._/@+-]+)( in /[A-Za-z0-9._/@+-]*)?( in the [A-Za-z0-9._/@+-]+ group( across [0-9]+ director(y|ies))?)?|the [A-Za-z0-9._/@+-]+ group( across [0-9]+ director(y|ies))? with [0-9]+ updates?)$'

# The pull request's answer of GitHub that is not one JSON value ends the pass.
json_answer() { # <what> <answer>
	jq -e . <<<"$2" >/dev/null 2>&1 || die "$1 is not an answer of GitHub"
}

level() { # <pull request json> <its commits, as the REST answer gives them>
	jq -r --argjson id "$DEPENDABOT_ID" --argjson rest "$2" '
		def bot: .author == $id and .committer == "web-flow" and .verified == true;
		if (.commits | length) == 0 or ($rest | length) == 0 or ([.commits[].oid] != [$rest[].sha]) or (all($rest[]; bot) | not) then "not-only-dependabot"
		# The commits have to be those of the head that is judged.
		elif .commits[-1].oid != .headRefOid then "unreadable"
		else
			([.commits[].messageBody] | join("\n")) as $m
			| [$m | scan("(?m)^- dependency-name:")] as $named
			| [$m | scan("(?m)^  update-type: version-update:semver-([a-z]+)") | .[0]] as $types
			| if any($types[]; . != "patch" and . != "minor") then "major"
			  elif ($named | length) > 0 and ($types | length) == ($named | length) then "minor"
			  else "unreadable" end
		end' <<<"$1"
}

# The names Dependabot's commits give; first-seen.sh holds the same names among the new entries of the lock.
named_held() { # <pull request json>
	local name
	for name in $HOLD_DEPS; do
		[ "$(jq --arg l "- dependency-name: $name" '[.commits[].messageBody | split("\n")[] | select(. == $l)] | length' <<<"$1")" = 0 ] || return 0
	done
	return 1
}

# Dependabot's own trailer, and the only one this job ever writes: release notes quoted in a
# message can carry anybody's.
SIGNOFF="Signed-off-by: dependabot[bot] <support@github.com>"
# Every commit ends with it: it is looked for in the last paragraph of each message.
signed() { # <pull request json>
	jq -e --arg l "$SIGNOFF" 'all(.commits[]; .messageBody | gsub("\r"; "") | sub("\\s+$"; "")
		| split("\n\n") | last // "" | split("\n") | any(. == $l))' <<<"$1" >/dev/null
}

# Standard input is a dependabot.yml: every entry of updates has target-branch develop, once, and
# nothing changes how the branches are named. Anything it cannot follow is no.
all_develop() {
	awk '
		/^[[:space:]]*(#|$)/ { next }
		/pull-request-branch-name/ { bad = 1 }
		/^updates:[[:space:]]*(#.*)?$/ { inside = 1; next }
		!inside { next }
		{
			line = $0
			match(line, /^ */)
			depth = RLENGTH
			if (substr(line, depth + 1, 2) == "- " && (items == 0 || depth == at)) {
				if (items > 0 && found != 1) bad = 1
				if (items == 0) at = depth
				items++
				found = 0
				line = sprintf("%*s", depth + 2, "") substr(line, depth + 3)
				depth += 2
			} else if (depth <= at) {
				inside = 0
				next
			}
			if (line ~ /target-branch/) {
				if (depth == at + 2 && line ~ /^ *target-branch: *("develop"|\047develop\047|develop) *(#.*)?$/) found++
				else bad = 1
			}
		}
		END {
			if (items > 0 && found != 1) bad = 1
			exit (bad || items == 0)
		}'
}

# T: the date of the oldest commit of the unbroken run, along the first parents of main from its tip,
# whose dependabot.yml sends everything to develop. Pages of history are read until that run ends or
# reaches back past the oldest candidate, twenty at most: stopping early can only make T later.
# Nothing is printed, and nothing is classified, when it cannot be said.
since() { # <creation date of the oldest candidate>
	local page nodes="[]" cursor="" chain date blob checked="" t="" i
	local -a after=()
	for ((i = 0; i < 20; i++)); do
		# shellcheck disable=SC2016 # GraphQL variables, not shell ones
		page="$(gh api graphql -f query='query($o:String!,$r:String!,$after:String){repository(owner:$o,name:$r){ref(qualifiedName:"refs/heads/main"){target{... on Commit{history(first:100,after:$after){pageInfo{hasNextPage endCursor} nodes{oid committedDate parents(first:1){nodes{oid}} file(path:".github/dependabot.yml"){object{... on Blob{oid}}}}}}}}}}' \
			-f o="${REPO%/*}" -f r="${REPO#*/}" "${after[@]}")" || return 1
		# Both through standard input: the history is too long for an argument.
		nodes="$(printf '%s\n%s\n' "$nodes" "$page" | jq -cs '.[0] + .[1].data.repository.ref.target.history.nodes')" || return 1
		chain="$(jq -r '. as $n | (reduce $n[] as $c ({}; .[$c.oid] = $c)) as $by
			| $n[0] | recurse($by[.parents.nodes[0].oid // ""] // empty)
			| [.committedDate, (.file.object.oid // "-")] | @tsv' <<<"$nodes")" || return 1
		cursor="$(jq -r '.data.repository.ref.target.history.pageInfo | if .hasNextPage then .endCursor else "" end' <<<"$page")"
		date="$(tail -n 1 <<<"$chain" | cut -f1)"
		if [ -z "$cursor" ] || [ "$(date -u -d "$date" +%s)" -lt "$(date -u -d "$1" +%s)" ]; then break; fi
		after=(-f after="$cursor")
	done
	while IFS=$'\t' read -r date blob; do
		[ "$blob" != - ] || break
		if [ "$blob" != "$checked" ]; then
			gh api -H "Accept: application/vnd.github.raw+json" "repos/$REPO/git/blobs/$blob" </dev/null | all_develop || break
			checked="$blob"
		fi
		t="$date"
	done <<<"$chain"
	if [ -n "$t" ]; then printf '%s\n' "$t"; fi
}

# Dependabot's own pull request, by the numeric id that GitHub's REST answer gives: the login
# of the list is not the proof.
dependabot_pull() { # <number>
	local pull
	pull="$(gh api "repos/$REPO/pulls/$1" --jq '{id: .user.id, type: .user.type, login: .user.login}')" || die "the pull request #$1 cannot be read"
	json_answer "the pull request #$1" "$pull"
	jq -e --argjson id "$DEPENDABOT_ID" '.id == $id and .type == "Bot" and .login == "dependabot[bot]"' <<<"$pull" >/dev/null
}

# The commits of a pull request as the REST answer gives them: the hash, the numeric id of the author, the login
# of the committer, and whether GitHub verified the signature.
commits_rest() { # <number>
	gh api --paginate "repos/$REPO/pulls/$1/commits" \
		--jq '.[] | {sha: .sha, author: (.author.id // null), committer: (.committer.login // null), verified: (.commit.verification.verified // false)}' | jq -cs .
}

# The tree the merge would leave, and the tree of develop, each as one "path mode sha" row per
# entry. They are equal when the pull request would change nothing: develop already has it.
nothing_to_merge() { # <merge commit oid>
	local left right
	left="$(gh api "repos/$REPO/git/trees/$1?recursive=1" \
		--jq 'if .truncated then error("truncated") else .tree[] | select(.type != "tree") | [.path, .mode, .sha] | @tsv end')" || die "the tree of a merge commit cannot be read"
	right="$(gh api "repos/$REPO/git/trees/develop?recursive=1" \
		--jq 'if .truncated then error("truncated") else .tree[] | select(.type != "tree") | [.path, .mode, .sha] | @tsv end')" || die "the tree of develop cannot be read"
	[ -n "$left" ] && [ -n "$right" ] || die "a tree that was read is empty"
	[ "$left" = "$right" ]
}

# On main nobody has moved it; on develop only the app has, once: the app is what retargets it.
security() { # <number> <head ref> <created at> <base>
	local moves expected=""
	[[ "$2" != */develop/* ]] || return 1
	[ -n "$SINCE" ] && [ "$(date -u -d "$3" +%s)" -gt "$(date -u -d "$SINCE" +%s)" ] || return 1
	[ "$4" = main ] || expected="$(printf '%s\t%s\tBot' "$APP_BOT_ID" "$APP_LOGIN")"
	moves="$(issue_gh api --paginate "repos/$REPO/issues/$1/events?per_page=100" \
		--jq '.[] | select(.event == "base_ref_changed") | [.actor.id, .actor.login, .actor.type] | @tsv')" || die "the events of #$1 cannot be read"
	[ "$moves" = "$expected" ]
}

# Open or not, only what the bot wrote counts as already said.
tell() { # <line>...
	local issues issue number written line
	local -a new=()
	issues="$(issue_gh api --paginate "repos/$REPO/issues?state=all&creator=github-actions%5Bbot%5D&per_page=100" \
		--jq '.[] | select(.pull_request == null)' | jq -cs .)"
	issue="$(jq -c --arg t "$TITLE_ISSUE" --arg b "$BOT" '[.[] | select(.title == $t and .user.login == $b)] | max_by(.number) // empty' <<<"$issues")"
	number="" written=""
	if [ -n "$issue" ]; then
		number="$(jq -r .number <<<"$issue")"
		# Anyone with write access can edit a body or a comment: only an unedited comment of the bot counts.
		written="$(issue_gh api --paginate "repos/$REPO/issues/$number/comments?per_page=100" \
			--jq ".[] | select(.user.login == \"$BOT\" and .updated_at == .created_at) | .body")"
	fi
	for line in "$@"; do
		grep -qF -- "$line" <<<"$written" || new+=("- $line")
	done
	[ "${#new[@]}" -gt 0 ] || return 0
	if [ -z "$number" ]; then
		number="$(issue_gh issue create -R "$REPO" --title "$TITLE_ISSUE" --label type:deps --body "$(printf '%s\n' "${new[@]}")")"
		issue_gh issue comment "$number" -R "$REPO" --body "$(printf '%s\n' "${new[@]}")" >/dev/null
		return 0
	fi
	[ "$(jq -r .state <<<"$issue")" = open ] || issue_gh issue reopen "$number" -R "$REPO" >/dev/null
	issue_gh issue comment "$number" -R "$REPO" --body "$(printf '%s\n' "${new[@]}")" >/dev/null
}

waiting=()
done_one=0
# The open pull requests of Dependabot are asked for by their author, and a list that reaches its limit
# is said to be cut short: the rest is not seen, and that is not taken for none.
raw="$(gh pr list -R "$REPO" --state open --limit 100 --search "author:app/dependabot" --json number,createdAt,author,isDraft,isCrossRepository,baseRefName)"
json_answer "the list of pull requests" "$raw"
[ "$(jq length <<<"$raw")" -lt 100 ] || waiting+=("the open pull requests of Dependabot were cut short at 100: the rest wait for a pass that sees them")
listed="$(jq -r '.[] | select((.author.login == "app/dependabot" or .author.login == "dependabot[bot]")
	and (.isDraft | not) and (.isCrossRepository | not)
	and (.baseRefName == "main" or .baseRefName == "develop")) | "\(.createdAt) \(.number)"' <<<"$raw")"
numbers="$(cut -d' ' -f2 <<<"$listed")"
oldest="$(sort <<<"$listed" | sed -n '1p' | cut -d' ' -f1)"
SINCE=""
[ -z "$oldest" ] || SINCE="$(since "$oldest")" || SINCE=""
for n in $numbers; do
	[[ "$n" =~ ^[0-9]+$ ]] || continue
	pr="$(gh pr view "$n" -R "$REPO" --json number,title,body,author,isDraft,isCrossRepository,createdAt,baseRefName,headRefName,headRefOid,mergeStateStatus,commits,potentialMergeCommit)"
	json_answer "the pull request #$n" "$pr"
	# Asked again of the pull request itself: the list was read a moment ago. Whose it is,
	# GitHub's REST answer says.
	jq -e '(.isDraft | not) and (.isCrossRepository | not) and (.baseRefName == "main" or .baseRefName == "develop")' <<<"$pr" >/dev/null || continue
	sha="$(jq -r .headRefOid <<<"$pr")"
	ref="$(jq -r .headRefName <<<"$pr")"
	base="$(jq -r .baseRefName <<<"$pr")"
	# A version update says so in its head and is left alone.
	[[ "$ref" != */develop/* ]] || continue
	if ! dependabot_pull "$n" || ! security "$n" "$ref" "$(jq -r .createdAt <<<"$pr")" "$base"; then
		waiting+=("#$n at ${sha:0:12}: it cannot be shown to be a security update")
		continue
	fi
	if [ "$base" = main ]; then
		gh pr edit "$n" -R "$REPO" --base develop >/dev/null
		say "#$n retargeted to develop; it is judged on the next pass"
		continue
	fi
	# A merge that would change nothing: develop already has this update, so the pull request is closed, not queued.
	# A merge that cannot be computed is left to the rules below.
	if merge_oid="$(jq -r '.potentialMergeCommit.oid // empty' <<<"$pr")" && [[ "$merge_oid" =~ ^[0-9a-f]{40}$ ]]; then
		if nothing_to_merge "$merge_oid"; then
			gh pr close "$n" -R "$REPO" --comment "develop already has this update; nothing to merge here." >/dev/null
			say "#$n is closed: develop already has this update"
			continue
		fi
	fi
	# shellcheck disable=SC2016 # GraphQL variables, not shell ones
	queued="$(gh api graphql -f query='query($o:String!,$r:String!,$n:Int!){repository(owner:$o,name:$r){pullRequest(number:$n){id isInMergeQueue}}}' \
		-f o="${REPO%/*}" -f r="${REPO#*/}" -F n="$n" --jq '.data.repository.pullRequest | "\(.id) \(.isInMergeQueue)"')"
	[[ "$queued" =~ ^[A-Za-z0-9_=-]+\ (true|false)$ ]] || die "the merge queue state of #$n is not an answer of GitHub"
	[ "${queued#* }" = false ] || { say "#$n is in the queue"; continue; }
	verdict="$(GH_TOKEN="$ISSUE_TOKEN" timeout 120 bash "$SEEN" "$n" "$sha" develop)" || verdict=unknown
	if [ "$verdict" = new ]; then
		say "#$n is seen for the first time"
		continue
	fi
	rest_commits="$(commits_rest "$n")"
	found="$(level "$pr" "$rest_commits")"
	state="$(jq -r .mergeStateStatus <<<"$pr")"
	if [ "$found" != minor ]; then
		waiting+=("#$n at ${sha:0:12}: $found")
		continue
	fi
	if named_held "$pr" || [ "$verdict" = held ]; then
		waiting+=("#$n at ${sha:0:12}: it changes what verifies release signatures")
		continue
	fi
	case "$state" in
	CLEAN | BEHIND) ;;
	DIRTY)
		waiting+=("#$n at ${sha:0:12}: it conflicts with develop")
		continue
		;;
	*)
		say "#$n waits for its checks: $state"
		continue
		;;
	esac
	if ! signed "$pr"; then
		waiting+=("#$n at ${sha:0:12}: a commit of it lacks Dependabot's sign-off")
		continue
	fi
	# The queue writes the commit itself, from the title of the pull request and its number: this job
	# cannot give it a subject. A title that would not make one clean line of 200 characters at most
	# waits for a person.
	if ! jq -e --arg n "$n" --arg re "$TITLE_RE" '.title | (test("[[:cntrl:]]") | not) and test($re) and ((. + " (#\($n))") | length) <= 200' <<<"$pr" >/dev/null; then
		waiting+=("#$n at ${sha:0:12}: its title is not the title Dependabot gives, of one line and 200 characters at most")
		continue
	fi
	# One entry a pass.
	[ "$done_one" = 0 ] || { say "#$n is queued on the next pass: one entry a pass"; continue; }
	case "$verdict" in
	ready) ;;
	young)
		waiting+=("#$n at ${sha:0:12}: it was first seen less than 7 days ago; it is queued after that, or merge it by hand if it is urgent")
		continue
		;;
	*)
		waiting+=("#$n at ${sha:0:12}: how long what it proposes has been seen cannot be told")
		continue
		;;
	esac
	now_sha="$(gh api "repos/$REPO/pulls/$n" --jq .head.sha)"
	[[ "$now_sha" =~ ^[0-9a-f]+$ ]] || die "the head of #$n is not an answer of GitHub"
	if [ "$now_sha" != "$sha" ]; then
		say "#$n moved while it was judged: it is left for the next pass"
		continue
	fi
	# The squash of the queue takes its message from the pull request: no line naming anybody else as
	# "...-by" stays in it, and develop asks for a sign-off.
	body="$(jq -r .body <<<"$pr" | tr -d '\r')"
	clean="$(grep -viE '^[a-z-]+-by:' <<<"$body" || true)"$'\n\n'"$SIGNOFF"
	trailers="$(grep -iE '^[a-z-]+-by:' <<<"$body" || true)"
	[ "$trailers" = "$SIGNOFF" ] ||
		gh pr edit "$n" -R "$REPO" --body "$clean" >/dev/null
	# shellcheck disable=SC2016 # GraphQL variables, not shell ones
	if gh api graphql -f query='mutation($id:ID!,$sha:GitObjectID!){enqueuePullRequest(input:{pullRequestId:$id,expectedHeadOid:$sha}){clientMutationId}}' \
		-f id="${queued% *}" -f sha="$sha" >/dev/null; then
		done_one=1
		say "#$n is in the queue"
	else
		waiting+=("#$n at ${sha:0:12}: GitHub refused to queue it")
	fi
done

# The issue of what waits is written with the job's own token, which holds issues write: the app holds no
# issues permission, and the Actions bot is the author that the next pass finds.
[ "${#waiting[@]}" -eq 0 ] || tell "${waiting[@]}"
# A call that failed on the way, and was not one that ends the pass, still makes the pass fail.
[ ! -s "$errflag" ] || exit 1
