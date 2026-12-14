#!/usr/bin/env bash
#
# .github/scripts/checks/signing-key-isolation.py on the real workflows, one
# change at a time. The six privileged jobs are pinned whole by hash, so every
# change to any field of them is refused, and the mutants below are generated
# from the workflow itself (every value of every field of sign, sign-packages,
# seal, attest, attest-signatures and release, every step removed, a field
# added) besides the named forms found in review. What is outside those jobs
# passes, unless it takes the key or a token. A job that calls a workflow of
# the repository is pinned with the file it calls, so a change inside that
# file is a change of the job.
#
# A fixed definition and a tripwire on it, not a proof about the release.
#
# Requires: python3 with PyYAML.
# shellcheck disable=SC2016
set -u

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
GATE="$HERE/.github/scripts/checks/signing-key-isolation.py"
WORKFLOWS="$HERE/.github/workflows"
REAL="$WORKFLOWS/release.yml"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
pass=0
fail=0
n=0

check() { # <description> <expected> <actual>
	if [ "$2" = "$3" ]; then
		echo "ok    $1"
		pass=$((pass + 1))
	else
		echo "FAIL  $1"
		echo "        expected: $2"
		echo "        actual:   $3"
		fail=$((fail + 1))
	fi
}

# <file> <python body> -> status of the gate over the workflows after that file was changed.
# The gate reads a directory, and a job that calls a workflow of the repository is
# pinned with the file it calls, so the scratch copy is the whole folder of the
# workflows and not release.yml alone. The body changes the parsed file, or leaves
# `text` as the content of the file, or removes the file.
run_gate() {
	n=$((n + 1))
	mkdir -p "$WORK/$n"
	cp -R "$WORKFLOWS/." "$WORK/$n/"
	if ! python3 - "$WORK/$n/$1" "$2" <<'PY'
import os, sys, yaml
path, body = sys.argv[1], sys.argv[2]
spec = yaml.safe_load(open(path))
KEY = {"GLYNDOR_RELEASE_ED25519_KEY": "${{ secrets.GLYNDOR_RELEASE_ED25519_KEY }}"}
def step(job, prefix):
    return next(s for s in spec["jobs"][job]["steps"] if s.get("name", "").startswith(prefix))
def before(job, prefix, new):
    steps = spec["jobs"][job]["steps"]
    steps.insert(steps.index(step(job, prefix)), new)
text = None
exec(body)
if os.path.exists(path):
    open(path, "w").write(text if text is not None else yaml.safe_dump(spec, sort_keys=False, width=1000))
PY
	then
		# A plant that could not be applied (a job or a step that is not there) is not a refusal.
		echo "the-plant-did-not-apply"
		return
	fi
	python3 "$GATE" "$WORK/$n" >"$WORK/out" 2>&1
	echo $?
}
refused() { check "$1" 1 "$(run_gate release.yml "$2")"; }
accepted() { check "$1" 0 "$(run_gate release.yml "$2")"; }
# <file> <description> <body> -> the gate refuses it, or lets it pass.
refused_in() { check "$2" 1 "$(run_gate "$1" "$3")"; }
accepted_in() { check "$2" 0 "$(run_gate "$1" "$3")"; }
gate_dir() { python3 "$GATE" "$1" >/dev/null 2>&1; echo $?; }

check "the shipped workflows pass" 0 "$(gate_dir "$HERE/.github/workflows")"
accepted "release.yml loaded and written back unchanged" "pass"
check "the hashes are reproducible" "$(grep -v '^#' "$HERE/.github/scripts/checks/release-pinned.txt")" "$(python3 "$GATE" --print-hashes "$HERE/.github/workflows")"
# A Dependabot pull request moves the commit an action is pinned to; that must not need a
# new hash here, while another action, a tag or no pin at all must.
accepted "a new commit for every action of the release jobs passes" "
import re
def bump(node):
    if isinstance(node, dict):
        for k, v in node.items():
            if k == 'uses' and isinstance(v, str):
                node[k] = re.sub(r'@[0-9a-f]{40}\$', '@' + 'c' * 40, v)
            else:
                bump(v)
    elif isinstance(node, list):
        for v in node:
            bump(v)
bump(spec['jobs'])"
refused "the first action of the sign job renamed under the same commit" "spec['jobs']['sign']['steps'][0].update(uses='actions/cache@3d3c42e5aac5ba805825da76410c181273ba90b1')"
refused "the first action of the release job pinned to a tag" "spec['jobs']['release']['steps'][0].update(uses='actions/checkout@v7')"
refused "the first action of the release job with its pin removed" "spec['jobs']['release']['steps'][0].update(uses='actions/checkout')"
# The jobs that sign the packages and seal the set hold the key and are held whole; the job that
# publishes has the right to write a release and never the key, and no job has both. A key job
# without its environment, a publisher with the key, and a sealer with the right to write each
# say why they are refused.
KEYJOB="{'runs-on': 'ubuntu-latest', 'steps': [{'run': 'true', 'env': KEY}]}"
refused "a packager job that takes the key" "spec['jobs']['packager'] = $KEYJOB"
refused "a seal job that can mint a token" "spec['jobs']['seal']['permissions']['id-token'] = 'write'"
refused "the key in the publishing job" "step('release', 'Create GitHub Release')['env'] = KEY"
check "...which says the publishing job may not hold it" 1 "$(grep -c 'job `release`: holds the key' "$WORK/out")"
refused "the environment taken off the signing job" "del spec['jobs']['sign']['environment']"
check "...and says the key was read without it" 1 "$(grep -c 'job `sign`: reads the key without `environment: release`' "$WORK/out")"
refused "the environment taken off the sealing job" "del spec['jobs']['seal']['environment']"
refused "the environment of the package signer changed" "spec['jobs']['sign-packages']['environment'] = 'elsewhere'"
refused "the right to write a release in the sealing job" "spec['jobs']['seal']['permissions']['contents'] = 'write'"
check "...which says the key and the right to write are never in one job" 1 "$(grep -c 'a permission to write' "$WORK/out")"
refused "a job of any other name that seals" "spec['jobs']['seal2'] = $KEYJOB"
refused "the publishing job without its hash held" "spec['jobs']['release']['timeout-minutes'] = 99"
check "the failure says which job to review and how to regenerate" 1 "$(run_gate release.yml "step('sign', 'Sign binary')['name'] = 'x'" >/dev/null; grep -c 'job `sign` changed: review the whole diff.*--print-hashes' "$WORK/out")"

# A job that calls a workflow of the repository is pinned with the file it calls: a change
# inside that file is a change of the job, and a called workflow that is not there is a
# change as well.
refused_in reusable-release-attest-signatures.yml "a change inside the workflow a pinned job calls is a change of the job" \
	"dl = next(s for s in spec['jobs']['attest-signatures']['steps'] if 'download-artifact' in s.get('uses', '')); dl['with']['pattern'] = '*'"
check "...and says which job to review" 1 "$(grep -c 'job `attest-signatures` changed' "$WORK/out")"
refused_in reusable-release-attest-signatures.yml "a pinned job whose called workflow is missing is reported" "os.remove(path)"
check "...with the same message" 1 "$(grep -c 'job `attest-signatures` changed' "$WORK/out")"
check "...and no traceback of its own" 0 "$(grep -c Traceback "$WORK/out")"
accepted_in reusable-release-attest-signatures.yml "a comment in the called workflow does not move the hash" \
	"text = open(path).read() + '# a comment\n'"

# The called workflow is held whole with the job that calls it: its own permissions at the top
# are part of the hash, a file that says nothing is a change of the job, and a file that is not
# there stops the regeneration of the hashes.
refused_in reusable-release-attest-signatures.yml "the called workflow may write at the top, in attest-signatures" \
	"spec['permissions'] = {'contents': 'write'}"
check "...and says which job to review" 1 "$(grep -c 'job `attest-signatures` changed' "$WORK/out")"

empty="$(mktemp -d "$WORK/empty.XXXXXX")"
cp -R "$WORKFLOWS/." "$empty/"
: >"$empty/reusable-release-attest-signatures.yml"
python3 "$GATE" "$empty" >"$WORK/out" 2>&1
status=$?
check "a called workflow truncated to nothing is a changed job" 1 "$([ "$status" -ne 0 ] && echo 1 || echo 0)"
check "...and says which job to review" 1 "$(grep -c 'job `attest-signatures` changed' "$WORK/out")"
check "...and names no other job" 0 "$(grep 'job `[^`]*` changed' "$WORK/out" | grep -cv 'job `attest-signatures` changed')"

missing="$(mktemp -d "$WORK/missing.XXXXXX")"
cp -R "$WORKFLOWS/." "$missing/"
rm "$missing/reusable-release-attest-signatures.yml"
python3 "$GATE" --print-hashes "$missing" >"$WORK/out" 2>"$WORK/err"
status=$?
check "--print-hashes says which called workflow is missing" 2 "$status"
check "...and names it" 1 "$(grep -c 'reusable-release-attest-signatures.yml' "$WORK/err")"

# --- every field of the six jobs, generated from the workflow ------------------------------------
# The job that attests the signatures calls a workflow of the repository, and its steps are in
# that file: the mutant of one of them is planted there, and the pin of the job moves with it.
python3 - "$REAL" "$WORK" <<'PY'
import copy, os, sys, yaml
real = yaml.safe_load(open(sys.argv[1]))
called = yaml.safe_load(open(os.path.join(os.path.dirname(sys.argv[1]), "reusable-release-attest-signatures.yml")))
out = sys.argv[2]
count = 0
def leaves(node, path=()):
    if isinstance(node, dict):
        for k, v in node.items():
            yield from leaves(v, path + (k,))
    elif isinstance(node, list):
        for i, v in enumerate(node):
            yield from leaves(v, path + (i,))
    else:
        yield path, node
def dump(spec, name):
    yaml.safe_dump(spec, open(f"{out}/{name}", "w"), sort_keys=False, width=1000)
def write(spec, called_spec):
    """The mutant: release.yml, and the workflow the attesting job calls."""
    global count
    count += 1
    dump(spec, f"m{count}.yml")
    dump(called_spec, f"c{count}.yml")
def put(job, path, fn):
    """One field of the job itself, which is in release.yml."""
    spec = copy.deepcopy(real)
    node = spec["jobs"][job]
    for p in path[:-1]:
        node = node[p]
    node[path[-1]] = fn(node[path[-1]])
    write(spec, called)
for job, in_called in (("sign", False), ("sign-packages", False), ("seal", False), ("attest", False), ("attest-signatures", True), ("release", False)):
    for path, value in leaves(real["jobs"][job]):
        put(job, path, lambda v: (not v) if isinstance(v, bool) else v + 1 if isinstance(v, int) else str(v) + "x")
    steps = (called if in_called else real)["jobs"][job]["steps"]
    for i in range(len(steps)):
        spec = copy.deepcopy(called if in_called else real)
        del spec["jobs"][job]["steps"][i]
        write(copy.deepcopy(real) if in_called else spec, spec if in_called else called)
    for field, value in (("if", "false"), ("continue-on-error", True), ("environment", "x"), ("outputs", {"a": "b"})):
        spec = copy.deepcopy(real)
        spec["jobs"][job][field] = value
        write(spec, called)
    for s in range(len(steps)):
        for field, value in (("if", "false"), ("continue-on-error", True), ("working-directory", "."), ("env", {"X": "1"})):
            spec = copy.deepcopy(called if in_called else real)
            spec["jobs"][job]["steps"][s][field] = value
            write(copy.deepcopy(real) if in_called else spec, spec if in_called else called)
print(count)
PY
survivors=0
total=0
for f in "$WORK"/m*.yml; do
	total=$((total + 1))
	d="$WORK/d$total"
	mkdir -p "$d"
	# The two files the gate reads for the six jobs: release.yml and the workflow the job that
	# attests the signatures calls. The rest of the workflows hold no key and are not pinned,
	# as the first check of this file says, so the gate says the same of every mutant.
	cp "$WORKFLOWS/release.yml" "$WORKFLOWS/reusable-release-attest-signatures.yml" "$d"/
	name="${f##*/}"
	cp "$f" "$d/release.yml"
	cp "$WORK/c${name#m}" "$d/reusable-release-attest-signatures.yml"
	[ "$(gate_dir "$d")" = 1 ] || { survivors=$((survivors + 1)); echo "SURVIVED $f"; }
done
check "no generated change of the six jobs passes ($total of them)" 0 "$survivors"
check "at least two hundred changes were generated" 1 "$([ "$total" -ge 200 ] && echo 1 || echo 0)"

# --- the forms found in review ---------------------------------------------------------------
for job_step in "sign:Sign binary" "sign-packages:Sign package" "attest:Check the artifacts" "attest-signatures:Gather the signatures" "seal:Generate checksums" "release:Create GitHub Release"; do
	job="${job_step%%:*}"
	step="${job_step#*:}"
	# The steps of the job that attests the signatures live in the workflow it calls, and a
	# change in that file is a change of the job.
	file="release.yml"
	[ "$job" = "attest-signatures" ] && file="reusable-release-attest-signatures.yml"
	refused_in "$file" "a build before the step, in $job" "before('$job', '$step', {'name': 'x', 'run': 'cargo build --release'})"
	refused_in "$file" "a helper outside the release folder, in $job" "before('$job', '$step', {'name': 'x', 'run': 'bash .github/scripts/build-and-inspect.sh'})"
	refused_in "$file" "a comment that ends in a backslash hiding a build, in $job" "before('$job', '$step', {'name': 'x', 'run': '# ignored \\\\\\\\\\ncargo build --release\n'})"
	refused_in "$file" "another checkout with other inputs, in $job" "before('$job', '$step', {'uses': 'actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1', 'with': {'repository': 'other/repo', 'path': '.github'}})"
	refused_in "$file" "if: false on a step, in $job" "step('$job', '$step')['if'] = 'false'"
	refused_in "$file" "continue-on-error on a step, in $job" "step('$job', '$step')['continue-on-error'] = True"
	refused_in "$file" "a variable the pinned line runs, in $job" "step('$job', '$step')['env'] = {'venv_py': '\${{ runner.temp }}/artifacts/x'}"
done
refused "another download that escapes runner.temp through the matrix" "spec['jobs']['sign']['steps'].insert(1, {'uses': 'actions/download-artifact@9000827ccba6bdab643e8b6fd33ac0654aef8333', 'with': {'path': '\${{ matrix.dest }}'}})"
refused "the artifact copied over the signer by a relative path" "before('sign', 'Sign binary', {'name': 'x', 'working-directory': '.github/scripts/release', 'run': 'cp \"\$RUNNER_TEMP/artifacts/\$ASSET\" sign.py'})"
refused "a shell on the signing step" "step('sign', 'Sign binary')['shell'] = 'python {0}'"
refused "a default shell on the workflow" "spec['defaults'] = {'run': {'shell': 'python {0}'}}"
refused "BASH_ENV in the environment of the workflow" "spec['env'] = {'BASH_ENV': '/x'}"
refused "a different permission on the workflow" "spec['permissions'] = {'contents': 'write'}"

# --- who holds the key and who mints ----------------------------------------------------------
refused "the key on the Debian build step" "step('attest', 'Check the artifacts')['env'] = KEY"
refused "toJSON(secrets) in a build" "step('attest', 'Check the artifacts')['env'] = {'ALL': '\${{ toJSON(secrets) }}'}"
refused "a secret picked by an expression" "step('attest', 'Check the artifacts')['env'] = {'K': '\${{ secrets[matrix.name] }}'}"
refused "tojson(secrets) in lower case" "step('attest', 'Check the artifacts')['env'] = {'ALL': '\${{ tojson(secrets) }}'}"
refused "the key by an upper case context" "step('attest', 'Check the artifacts')['env'] = {'K': '\${{ SECRETS.RELEASE_ED25519_KEY }}'}"
refused "the key by a lower case name" "step('attest', 'Check the artifacts')['env'] = {'K': '\${{ secrets.release_ed25519_key }}'}"
refused "the key by a mixed case index" "step('attest', 'Check the artifacts')['env'] = {'K': '\${{ Secrets[\"Release_Ed25519_Key\"] }}'}"
refused "toJSON in parentheses" "step('attest', 'Check the artifacts')['env'] = {'ALL': '\${{ toJSON((secrets)) }}'}"
refused "the context with spaces around the dot" "step('attest', 'Check the artifacts')['env'] = {'K': '\${{ secrets . ANY_NAME }}'}"
refused "the context after a tab" "step('attest', 'Check the artifacts')['env'] = {'K': '\${{\tsecrets.ANY_NAME }}'}"
refused "the context after a newline" "step('attest', 'Check the artifacts')['env'] = {'K': '\${{\nsecrets.ANY_NAME }}'}"
refused "the context in a key" "step('attest', 'Check the artifacts')['env'] = {'\${{ secrets.ANY_NAME }}': 'x'}"
refused "the context through a function" "step('attest', 'Check the artifacts')['env'] = {'K': '\${{ format(\"{0}\", secrets) }}'}"
refused "secrets: inherit on a job" "spec['jobs']['builds']['secrets'] = 'inherit'"
refused "the key in the environment of the workflow" "spec['env'] = KEY"
refused "the signing step moved into a job of another name" "spec['jobs']['extra'] = {'runs-on': 'ubuntu-latest', 'steps': [{'name': 'Sign', 'env': KEY, 'run': 'python3 .github/scripts/release/sign.py x'}]}"
refused "id-token on the builds job" "spec['jobs']['builds']['permissions']['id-token'] = 'write'"
refused "attestations: write on the builds job" "spec['jobs']['builds']['permissions']['attestations'] = 'write'"
refused "write-all on a job" "spec['jobs']['builds']['permissions'] = 'write-all'"
refused "a reusable workflow called with the key" "spec['jobs']['builds'] = {'uses': './.github/workflows/signer.yml', 'secrets': {'KEY': '\${{ secrets.GLYNDOR_RELEASE_ED25519_KEY }}'}}"
mkdir -p "$WORK/other"
printf 'jobs:\n  b:\n    runs-on: x\n    steps:\n      - run: echo\n        env:\n          K: ${{ secrets.GLYNDOR_RELEASE_ED25519_KEY }}\n' >"$WORK/other/other.yml"
check "the key in a job of another workflow" 1 "$(gate_dir "$WORK/other")"
printf 'jobs:\n  c:\n    uses: ./.github/workflows/x.yml\n    secrets: inherit\n' >"$WORK/other/other.yml"
check "secrets: inherit in a caller of another workflow" 1 "$(gate_dir "$WORK/other")"
printf 'permissions:\n  id-token: write\njobs:\n  deploy:\n    runs-on: x\n    steps:\n      - uses: some/oidc-action@v1\n' >"$WORK/other/other.yml"
check "a cloud deployment workflow with its own OIDC token is not the gate's business" 0 "$(gate_dir "$WORK/other")"
printf 'jobs:\n  b:\n    runs-on: x\n    steps:\n      - run: |\n          # secrets.GLYNDOR_RELEASE_ED25519_KEY is used only by release.yml\n          echo ok\n' >"$WORK/other/other.yml"
check "a comment in another workflow that names the key" 0 "$(gate_dir "$WORK/other")"

# --- what is outside the six jobs stays accepted -------------------------------------------
accepted "a change in the call of the verification" "spec['jobs']['verify']['name'] = 'check'"
accepted "a defaults block on a job that is not pinned" "spec['jobs']['builds']['defaults'] = {'run': {'shell': 'bash'}}"
accepted "a change in the call of the builds" "spec['jobs']['builds']['name'] = 'compile'"
accepted "the job token in a job that is not pinned" "spec['jobs']['builds']['with'] = {'token': '\${{ secrets.GITHUB_TOKEN }}'}"

echo
echo "$pass passed, $fail failed"
printf 'DONE %s %d %d\n' "${BASH_SOURCE[0]##*/}" "$pass" "$fail"
[ "$fail" -eq 0 ]
