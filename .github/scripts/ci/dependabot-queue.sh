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
# Environment: GH_TOKEN and REPO. HOLD_PATHS (path prefixes) and HOLD_DEPS (dependency names),
# separated by spaces, that a person merges.
set -euo pipefail
export LC_ALL=C

: "${REPO:?REPO is required}"
HOLD_PATHS="${HOLD_PATHS:-}"
HOLD_DEPS="${HOLD_DEPS:-}"
TITLE_ISSUE="Dependabot security updates are waiting for a person"
BOT="github-actions[bot]"
SEEN="$(dirname "${BASH_SOURCE[0]}")/first-seen.sh"
export HOLD_DEPS HOLD_PATHS

# Every call to GitHub has a deadline, so a hanging one cannot use up the time of the job.
# shellcheck disable=SC2032,SC2033 # timeout runs the program, not this function, which is meant
gh() { timeout "${GH_TIMEOUT:-60}" gh "$@"; }

say() { printf 'dependabot-queue: %s\n' "$*"; }

level() { # <pull request json>
	jq -r '
		def bot: (.authors // []) | length > 0 and (map(.login) - ["dependabot[bot]", "app/dependabot"] | length == 0);
		if (.commits | length) == 0 or (all(.commits[]; bot) | not) then "not-only-dependabot"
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
	[ -n "$t" ] && printf '%s\n' "$t"
}

# On main nobody has moved it; on develop only this job has, once.
security() { # <number> <head ref> <created at> <base>
	local moves expected=""
	[[ "$2" != */develop/* ]] || return 1
	[ -n "$SINCE" ] && [ "$(date -u -d "$3" +%s)" -gt "$(date -u -d "$SINCE" +%s)" ] || return 1
	[ "$4" = main ] || expected="$BOT"
	moves="$(gh api --paginate "repos/$REPO/issues/$1/events?per_page=100" \
		--jq '.[] | select(.event == "base_ref_changed") | .actor.login')" || return 1
	[ "$moves" = "$expected" ]
}

# Open or not, only what the bot wrote counts as already said.
tell() { # <line>...
	local issues issue number written line
	local -a new=()
	issues="$(gh api --paginate "repos/$REPO/issues?state=all&creator=github-actions%5Bbot%5D&per_page=100" \
		--jq '.[] | select(.pull_request == null)' | jq -cs .)"
	issue="$(jq -c --arg t "$TITLE_ISSUE" --arg b "$BOT" '[.[] | select(.title == $t and .user.login == $b)] | max_by(.number) // empty' <<<"$issues")"
	number="" written=""
	if [ -n "$issue" ]; then
		number="$(jq -r .number <<<"$issue")"
		# Anyone with write access can edit a body or a comment: only an unedited comment of the bot counts.
		written="$(gh api --paginate "repos/$REPO/issues/$number/comments?per_page=100" \
			--jq ".[] | select(.user.login == \"$BOT\" and .updated_at == .created_at) | .body")"
	fi
	for line in "$@"; do
		grep -qF -- "$line" <<<"$written" || new+=("- $line")
	done
	[ "${#new[@]}" -gt 0 ] || return 0
	if [ -z "$number" ]; then
		number="$(gh issue create -R "$REPO" --title "$TITLE_ISSUE" --label type:deps --body "$(printf '%s\n' "${new[@]}")")"
		gh issue comment "$number" -R "$REPO" --body "$(printf '%s\n' "${new[@]}")" >/dev/null
		return 0
	fi
	[ "$(jq -r .state <<<"$issue")" = open ] || gh issue reopen "$number" -R "$REPO" >/dev/null
	gh issue comment "$number" -R "$REPO" --body "$(printf '%s\n' "${new[@]}")" >/dev/null
}

waiting=()
done_one=0
listed="$(gh pr list -R "$REPO" --state open --limit 50 --json number,createdAt,author,isDraft,isCrossRepository,baseRefName \
	--jq ".[] | select((.author.login == \"app/dependabot\" or .author.login == \"dependabot[bot]\")
		and (.isDraft | not) and (.isCrossRepository | not)
		and (.baseRefName == \"main\" or .baseRefName == \"develop\")) | \"\(.createdAt) \(.number)\"")"
numbers="$(cut -d' ' -f2 <<<"$listed")"
oldest="$(sort <<<"$listed" | sed -n '1p' | cut -d' ' -f1)"
SINCE=""
[ -z "$oldest" ] || SINCE="$(since "$oldest")" || SINCE=""
for n in $numbers; do
	[[ "$n" =~ ^[0-9]+$ ]] || continue
	pr="$(gh pr view "$n" -R "$REPO" --json number,title,body,author,isDraft,isCrossRepository,createdAt,baseRefName,headRefName,headRefOid,mergeStateStatus,commits)"
	# Asked again of the pull request itself: the list was read a moment ago.
	jq -e '(.author.login == "app/dependabot" or .author.login == "dependabot[bot]") and (.isDraft | not)
		and (.isCrossRepository | not) and (.baseRefName == "main" or .baseRefName == "develop")' <<<"$pr" >/dev/null || continue
	sha="$(jq -r .headRefOid <<<"$pr")"
	ref="$(jq -r .headRefName <<<"$pr")"
	base="$(jq -r .baseRefName <<<"$pr")"
	# A version update says so in its head and is left alone.
	[[ "$ref" != */develop/* ]] || continue
	if ! security "$n" "$ref" "$(jq -r .createdAt <<<"$pr")" "$base"; then
		waiting+=("#$n at ${sha:0:12}: it cannot be shown to be a security update")
		continue
	fi
	if [ "$base" = main ]; then
		gh pr edit "$n" -R "$REPO" --base develop >/dev/null
		say "#$n retargeted to develop; it is judged on the next pass"
		continue
	fi
	# shellcheck disable=SC2016 # GraphQL variables, not shell ones
	queued="$(gh api graphql -f query='query($o:String!,$r:String!,$n:Int!){repository(owner:$o,name:$r){pullRequest(number:$n){id isInMergeQueue}}}' \
		-f o="${REPO%/*}" -f r="${REPO#*/}" -F n="$n" --jq '.data.repository.pullRequest | "\(.id) \(.isInMergeQueue)"')"
	[ "${queued#* }" = false ] || { say "#$n is in the queue"; continue; }
	verdict="$(timeout 120 bash "$SEEN" "$n" "$sha" develop)" || verdict=unknown
	if [ "$verdict" = new ]; then
		say "#$n is seen for the first time"
		continue
	fi
	found="$(level "$pr")"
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
	if ! jq -e --arg n "$n" '.title | (test("[[:cntrl:]]") | not) and ((. + " (#\($n))") | length) <= 200' <<<"$pr" >/dev/null; then
		waiting+=("#$n at ${sha:0:12}: its title is not one line of text that makes a subject of 200 characters at most")
		continue
	fi
	# One entry a pass.
	[ "$done_one" = 0 ] || continue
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
	if [ "$(gh api "repos/$REPO/pulls/$n" --jq .head.sha)" != "$sha" ]; then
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

[ "${#waiting[@]}" -eq 0 ] || tell "${waiting[@]}"
