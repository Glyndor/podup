#!/usr/bin/env bash
#
# The job guard of scheduled-retry.yml, read the way the repository reads workflows (ci_yaml.load,
# which refuses a duplicate key), and pinned three ways: its text, the trigger block and the
# permission map, and the ten watched workflow names against the ten files the script is given.
# Then the guard is EVALUATED: a small evaluator of the expression subset it uses runs it against
# concrete event contexts, so a semantic mistake in the text cannot pass.
#
# Requires: python3 with PyYAML.
set -u
export LC_ALL=C

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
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

# One line per assertion: <description> TAB <expected> TAB <actual>. A reader that cannot run is a
# failure, not an empty list of assertions.
rows="$(HERE="$HERE" python3 -I - <<'PY'
import json, os, re, sys, tempfile
import yaml

HERE = os.environ["HERE"]
sys.path.insert(0, os.path.join(HERE, ".github", "scripts", "lib"))
import ci_yaml

WF = os.path.join(HERE, ".github", "workflows", "scheduled-retry.yml")
out = []


def row(name, want, got):
    out.append(f"{name}\t{want}\t{got}")


# ---- the pins: text, triggers, permissions, names ------------------------------------------

spec = ci_yaml.load(WF)
on = spec.get("on", spec.get(True))
job = spec["jobs"]["retry"]
guard = " ".join(job["if"].split())
WANT_GUARD = ("${{ github.event.repository.default_branch != '' && github.ref == format('refs/heads/{0}', "
              "github.event.repository.default_branch) && (github.event_name == 'schedule' || "
              "github.event_name == 'workflow_dispatch' || (github.event_name == 'workflow_run' && "
              "github.event.workflow_run.event == 'schedule' && github.event.workflow_run.head_branch == "
              "github.event.repository.default_branch && github.event.workflow_run.head_repository.full_name "
              "== github.repository && (github.event.workflow_run.conclusion == 'failure' || "
              "github.event.workflow_run.conclusion == 'timed_out' || github.event.workflow_run.conclusion "
              "== 'startup_failure'))) }}")
row("the job guard is exactly the one pinned here", WANT_GUARD, guard)

triggers = {
    "branches": on["workflow_run"]["branches"],
    "types": on["workflow_run"]["types"],
    "workflows": on["workflow_run"]["workflows"],
    "schedule": [c["cron"] for c in on["schedule"]],
    "dispatch": on.get("workflow_dispatch"),
    "other": sorted(k for k in on if k not in ("workflow_run", "schedule", "workflow_dispatch")),
}
WANT_TRIGGERS = {
    "branches": ["main"],
    "types": ["completed"],
    "workflows": ["Security audit", "benchmark", "Dependabot security queue", "Dependabot security watch", "Fuzz", "pin-watch",
                  "podman-lane (develop nightly)", "podman-lane", "podman-version-watch", "Repository health"],
    "schedule": ["53 */4 * * *"],
    "dispatch": None,
    "other": [],
}
row("the trigger block is the one pinned here", json.dumps(WANT_TRIGGERS, sort_keys=True),
    json.dumps(triggers, sort_keys=True))

perms = {"workflow": spec.get("permissions"), "job": job.get("permissions")}
WANT_PERMS = {"workflow": {"contents": "read"},
              "job": {"actions": "write", "contents": "read", "issues": "write"}}
row("the permissions are the ones pinned here", json.dumps(WANT_PERMS, sort_keys=True),
    json.dumps(perms, sort_keys=True))

# The ten names the trigger watches, against the ten files the script is given (the WATCHED
# environment of the step that runs it), and each file by the name it declares.
step = next(s for s in job["steps"] if "WATCHED" in (s.get("env") or {}))
given = {e.split(":")[0] for e in step["env"]["WATCHED"].split()}
by_name = {}
for path in ci_yaml.workflows_in(os.path.join(HERE, ".github", "workflows")):
    name = ci_yaml.load(path).get("name")
    by_name.setdefault(name, []).append(os.path.basename(path))
mapped = set()
problems = []
for name in on["workflow_run"]["workflows"]:
    files = by_name.get(name, [])
    if len(files) != 1:
        problems.append(f"{name!r} names {len(files)} files")
    else:
        mapped.add(files[0])
if mapped != given:
    problems.append(f"named files {sorted(mapped)} differ from WATCHED {sorted(given)}")
for f in given:
    if not os.path.isfile(os.path.join(HERE, ".github", "workflows", f)):
        problems.append(f"{f} does not exist")
row("the ten watched names and the ten watched files are one to one", "match",
    "; ".join(problems) or "match")

# A duplicate key is refused by the loader the pins use.
with tempfile.NamedTemporaryFile("w", suffix=".yml", delete=False) as fh:
    fh.write("jobs:\n  retry:\n    if: a\n    if: b\n")
try:
    ci_yaml.load(fh.name)
    refused = "loaded"
except yaml.YAMLError:
    refused = "refused"
finally:
    os.unlink(fh.name)
row("a duplicate key in the workflow is refused by the loader", "refused", refused)


# ---- the evaluator: the subset the guard uses ----------------------------------------------
# Values: None (absent), strings, booleans. `==` and `!=` compare case-insensitively, and null
# compares as the empty string (GitHub converts it), so `null == ''` holds. `&&` and `||` give the
# operand that decides, as GitHub does.

TOKEN = re.compile(r"\s*(?:(?P<str>'(?:[^']|'')*')|(?P<op>&&|\|\||==|!=|[()!,])|(?P<id>[A-Za-z_][\w.\-]*))")


def tokenize(text):
    tokens, pos = [], 0
    text = text.rstrip()
    while pos < len(text):
        m = TOKEN.match(text, pos)
        if not m:
            raise ValueError(f"cannot read at {text[pos:]!r}")
        pos = m.end()
        if m.group("str") is not None:
            tokens.append(("str", m.group("str")[1:-1].replace("''", "'")))
        elif m.group("op") is not None:
            tokens.append(("op", m.group("op")))
        else:
            tokens.append(("id", m.group("id")))
    return tokens


def truthy(v):
    return v not in (None, "", False)


def equal(a, b):
    a = "" if a is None else a
    b = "" if b is None else b
    return str(a).lower() == str(b).lower()


def lookup(ctx, path):
    node = ctx
    for part in path.split("."):
        if not isinstance(node, dict):
            return None
        node = node.get(part)
    return node


class Parser:
    def __init__(self, tokens, ctx):
        self.t, self.i, self.ctx = tokens, 0, ctx

    def peek(self):
        return self.t[self.i] if self.i < len(self.t) else (None, None)

    def take(self, expect=None):
        tok = self.peek()
        if expect is not None and tok[1] != expect:
            raise ValueError(f"expected {expect!r}, got {tok[1]!r}")
        self.i += 1
        return tok

    def expr(self):
        left = self.conj()
        while self.peek()[1] == "||":
            self.take()
            right = self.conj()
            left = left if truthy(left) else right
        return left

    def conj(self):
        left = self.cmp()
        while self.peek()[1] == "&&":
            self.take()
            right = self.cmp()
            left = right if truthy(left) else left
        return left

    def cmp(self):
        left = self.unary()
        if self.peek()[1] in ("==", "!="):
            op = self.take()[1]
            right = self.unary()
            same = equal(left, right)
            return same if op == "==" else not same
        return left

    def unary(self):
        if self.peek()[1] == "!":
            self.take()
            return not truthy(self.unary())
        return self.primary()

    def primary(self):
        kind, value = self.take()
        if value == "(":
            inner = self.expr()
            self.take(")")
            return inner
        if kind == "str":
            return value
        if kind == "id":
            if self.peek()[1] == "(":
                self.take("(")
                args = [self.expr()]
                while self.peek()[1] == ",":
                    self.take(",")
                    args.append(self.expr())
                self.take(")")
                if value != "format":
                    raise ValueError(f"function {value} is not in the subset")
                text = args[0]
                for n, arg in enumerate(args[1:]):
                    text = text.replace("{%d}" % n, "" if arg is None else str(arg))
                return text
            if value in ("true", "false"):
                return value == "true"
            return lookup(self.ctx, value)
        raise ValueError(f"unexpected {value!r}")


def evaluate(expression, ctx):
    inner = re.match(r"^\$\{\{\s*(.*?)\s*\}\}$", expression)
    text = inner.group(1) if inner else expression
    parser = Parser(tokenize(text), ctx)
    value = parser.expr()
    if parser.i != len(parser.t):
        raise ValueError("trailing text")
    return truthy(value)


# ---- the contexts of the cases ---------------------------------------------------------------
REPO = "o/r"
WR = {"event": "schedule", "head_branch": "main", "head_repository": {"full_name": REPO},
      "conclusion": "failure"}


def ctx(event, ref="refs/heads/main", default="main", workflow_run=WR, no_repo=False):
    repository = {} if no_repo else {"default_branch": default}
    gh_event = {} if no_repo else {"repository": repository}
    if workflow_run is not None:
        gh_event["workflow_run"] = workflow_run
    return {"github": {"event_name": event, "ref": ref, "repository": REPO, "event": gh_event}}


def wr(**over):
    d = dict(WR)
    d.update(over)
    return d


CASES = [
    # workflow_run: the run that woke it must be a failed scheduled run of this repository's default branch
    ("a failed scheduled run of main continues", ctx("workflow_run"), True),
    ("a timed_out scheduled run of main continues", ctx("workflow_run", workflow_run=wr(conclusion="timed_out")), True),
    ("a startup_failure scheduled run of main continues", ctx("workflow_run", workflow_run=wr(conclusion="startup_failure")), True),
    ("a successful scheduled run is skipped", ctx("workflow_run", workflow_run=wr(conclusion="success")), False),
    ("a cancelled scheduled run is skipped", ctx("workflow_run", workflow_run=wr(conclusion="cancelled")), False),
    ("a skipped scheduled run is skipped", ctx("workflow_run", workflow_run=wr(conclusion="skipped")), False),
    ("an action_required scheduled run is skipped", ctx("workflow_run", workflow_run=wr(conclusion="action_required")), False),
    ("a pull request run from a fork's main is skipped",
     ctx("workflow_run", workflow_run=wr(event="pull_request", head_repository={"full_name": "other/repo"})), False),
    ("a pull request run from ci/x is skipped", ctx("workflow_run", workflow_run=wr(event="pull_request", head_branch="ci/x")), False),
    ("a push run of main is skipped", ctx("workflow_run", workflow_run=wr(event="push")), False),
    ("a manual run of main, seen as a workflow_run, is skipped", ctx("workflow_run", workflow_run=wr(event="workflow_dispatch")), False),
    ("a scheduled run of develop is skipped", ctx("workflow_run", workflow_run=wr(head_branch="develop")), False),
    ("a scheduled run of another repository is skipped", ctx("workflow_run", workflow_run=wr(head_repository={"full_name": "other/repo"})), False),
    ("a scheduled run with an empty head repository is skipped", ctx("workflow_run", workflow_run=wr(head_repository={"full_name": ""})), False),
    ("a scheduled run with no head repository is skipped",
     ctx("workflow_run", workflow_run={"event": "schedule", "head_branch": "main", "conclusion": "failure"}), False),
    ("a scheduled run with an empty head branch is skipped", ctx("workflow_run", workflow_run=wr(head_branch="")), False),
    ("a workflow_run with no run payload is skipped", ctx("workflow_run", workflow_run=None), False),
    ("a workflow_run with an empty default branch is skipped", ctx("workflow_run", default="", workflow_run=wr()), False),
    ("a workflow_run with no repository object is skipped", ctx("workflow_run", no_repo=True), False),
    # schedule
    ("a schedule on the default branch continues", ctx("schedule"), True),
    ("a schedule on another branch is skipped", ctx("schedule", ref="refs/heads/develop"), False),
    ("a schedule with an empty default branch is skipped", ctx("schedule", default=""), False),
    ("a schedule with no repository object is skipped", ctx("schedule", no_repo=True), False),
    # workflow_dispatch
    ("a manual start of main continues", ctx("workflow_dispatch"), True),
    ("a manual start of develop is skipped", ctx("workflow_dispatch", ref="refs/heads/develop"), False),
    ("a manual start of a tag named main is skipped", ctx("workflow_dispatch", ref="refs/tags/main"), False),
    ("a manual start with an empty default branch is skipped", ctx("workflow_dispatch", default=""), False),
    # events the guard does not name
    ("a push to main is skipped", ctx("push"), False),
    ("a pull_request_target on main is skipped", ctx("pull_request_target"), False),
    ("an issue_comment on main is skipped", ctx("issue_comment"), False),
]

for index, (name, context, want) in enumerate(CASES):
    try:
        got = evaluate(guard, context)
    except ValueError as err:
        got = f"error: {err}"
    row(f"guard: {name}", "continue" if want else "skip", "continue" if got is True else "skip" if got is False else got)

print("\n".join(out))
PY
)" || { fail=$((fail + 1)); echo "FAIL  the guard test could not read the workflow"; rows=""; }
while IFS=$'\t' read -r name want got; do
	check "$name" "$want" "$got"
done <<<"$rows"

echo "$pass passed, $fail failed"
printf 'DONE %s %d %d\n' "${BASH_SOURCE[0]##*/}" "$pass" "$fail"
[ "$fail" -eq 0 ]
