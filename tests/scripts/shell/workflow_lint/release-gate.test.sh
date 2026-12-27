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
refused "the sign job with write-all as its permissions" "spec['jobs']['sign']['permissions'] = 'write-all'"
check "...which says the key and a permission to write are never in one job" 1 "$(grep -c 'job `sign`: holds the key and a permission to write' "$WORK/out")"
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
printf 'on: push\npermissions:\n  id-token: write\njobs:\n  deploy:\n    runs-on: x\n    steps:\n      - uses: some/oidc-action@v1\n' >"$WORK/other/other.yml"
check "a cloud deployment workflow with its own OIDC token is not the gate's business" 0 "$(gate_dir "$WORK/other")"
printf 'on: push\njobs:\n  b:\n    runs-on: x\n    steps:\n      - run: |\n          # secrets.GLYNDOR_RELEASE_ED25519_KEY is used only by release.yml\n          echo ok\n' >"$WORK/other/other.yml"
check "a comment in another workflow that names the key" 0 "$(gate_dir "$WORK/other")"

# --- what is outside the six jobs stays accepted -------------------------------------------
accepted "a change in the call of the verification" "spec['jobs']['verify']['name'] = 'check'"
accepted "a defaults block on a job that is not pinned" "spec['jobs']['builds']['defaults'] = {'run': {'shell': 'bash'}}"
accepted "a change in the call of the builds" "spec['jobs']['builds']['name'] = 'compile'"
accepted "the job token in a job that is not pinned" "spec['jobs']['builds']['with'] = {'token': '\${{ secrets.GITHUB_TOKEN }}'}"

# --- the app's private key, read by the one job that mints the app's token ---------------------
# The job queue of dependabot-queue.yml is the one exception: it may read the app's private key
# in the step that mints the token, under its environment, and no other secret.
refused_in dependabot-queue.yml "another job that takes the app's private key" "spec['jobs']['other'] = {'runs-on': 'ubuntu-latest', 'steps': [{'run': 'true', 'env': {'K': '\${{ secrets.PODUP_BOT_PRIVATE_KEY }}'}}]}"
check "...which says the key may not be held there" 1 "$(grep -cF "job \`other\`: holds the key, which only \`sign\`, \`sign-packages\`, \`seal\` of release.yml may" "$WORK/out")"
accepted_in dependabot-queue.yml "the shipped dependabot-queue.yml passes" "text = open(path).read()"
refused_in dependabot-queue.yml "the environment taken off the queue job" "del spec['jobs']['queue']['environment']"
check "...which says the key was read without it" 1 "$(grep -cF "job \`queue\`: reads the app's private key without \`environment: dependabot-queue\`" "$WORK/out")"
refused_in dependabot-queue.yml "a second secret read by the queue job" "step('queue', 'Carry security updates')['env']['OTHER'] = '\${{ secrets.OTHER_TOKEN }}'"
check "...which says only the app's private key may be read" 1 "$(grep -cF "job \`queue\`: reads a secret other than \`PODUP_BOT_PRIVATE_KEY\`" "$WORK/out")"
# The minting step is one step, of one pinned action, with the four inputs the rule names and no others.
refused_in dependabot-queue.yml "the minting step pinned to another commit" "step('queue', 'Mint a token')['uses'] = 'actions/create-github-app-token@1111111111111111111111111111111111111111'"
check "...which says the step is not the pinned commit" 1 "$(grep -cF "job \`queue\`: the step that mints the app's token is not \`actions/create-github-app-token@acaece7d8da19e4b5d04e168913c70a76932682e\`" "$WORK/out")"
refused_in dependabot-queue.yml "an owner named in the minting step" "step('queue', 'Mint a token')['with']['owner'] = 'some-other-org'"
check "...which says the owner may not be set" 1 "$(grep -cF "sets \`owner\`, which it may not" "$WORK/out")"
refused_in dependabot-queue.yml "the workflow permission of the minting step" "step('queue', 'Mint a token')['with']['permission-workflows'] = 'write'"
check "...which says that permission may not be set" 1 "$(grep -cF "sets \`permission-workflows\`, which it may not" "$WORK/out")"
refused_in dependabot-queue.yml "the token revocation skipped in the minting step" "step('queue', 'Mint a token')['with']['skip-token-revoke'] = True"
check "...which says that input may not be set" 1 "$(grep -cF "sets \`skip-token-revoke\`, which it may not" "$WORK/out")"
refused_in dependabot-queue.yml "the key read with spaces around the dot" "step('queue', 'Mint a token')['with']['private-key'] = '\${{ secrets . PODUP_BOT_PRIVATE_KEY }}'"
check "...which says the value is not the one this file names" 1 "$(grep -cF "gives \`private-key\` other than" "$WORK/out")"
refused_in dependabot-queue.yml "the app named by another variable" "step('queue', 'Mint a token')['with']['app-id'] = '\${{ vars.OTHER_APP }}'"
check "...which says the app-id is not the one named" 1 "$(grep -cF "gives \`app-id\` other than" "$WORK/out")"
refused_in dependabot-queue.yml "a permission left out of the minting step" "del step('queue', 'Mint a token')['with']['permission-pull-requests']"
check "...which says the permission is missing" 1 "$(grep -cF "lacks \`permission-pull-requests\`" "$WORK/out")"
refused_in dependabot-queue.yml "an environment variable on the minting step" "step('queue', 'Mint a token')['env'] = {'X': '1'}"
check "...which says the step may not set it" 1 "$(grep -cF "the step that mints the app's token has \`env\`, which it may not" "$WORK/out")"
refused_in dependabot-queue.yml "a second step that mints the token" "before('queue', 'Carry security updates', {'name': 'Second mint', 'id': 'second', 'uses': 'actions/create-github-app-token@acaece7d8da19e4b5d04e168913c70a76932682e', 'with': {'app-id': '\${{ vars.PODUP_BOT_APP_ID }}', 'private-key': '\${{ secrets.PODUP_BOT_PRIVATE_KEY }}', 'permission-contents': 'write', 'permission-pull-requests': 'write'}})"
check "...which says exactly one step may mint" 1 "$(grep -cF "job \`queue\`: has 2 steps that mint the app's token, and must have exactly one" "$WORK/out")"
# The token is taken by one step, in its GH_TOKEN, and no other step reads the steps context.
refused_in dependabot-queue.yml "the minted token echoed by a step before the one that takes it" "before('queue', 'Carry security updates', {'name': 'Leak', 'run': 'echo \"\${{ steps.app.outputs.token }}\" | base64'})"
check "...which names the step that takes the token" 1 "$(grep -cF "job \`queue\`: reads the steps context outside \`GH_TOKEN\` of \`Carry security updates to develop\`" "$WORK/out")"
refused_in dependabot-queue.yml "the step that takes the token given another value" "step('queue', 'Carry security updates')['env']['GH_TOKEN'] = '\${{ github.token }}'"
check "...which says the step takes the minted token in GH_TOKEN" 1 "$(grep -cF "\`Carry security updates to develop\` does not take the token in \`GH_TOKEN\`" "$WORK/out")"
# The checkout of the queue reads the default branch only.
refused_in dependabot-queue.yml "the checkout of the head of a pull request" "spec['jobs']['queue']['steps'][0]['with']['ref'] = '\${{ github.event.pull_request.head.sha }}'"
check "...which says the checkout takes no ref" 1 "$(grep -cF "job \`queue\`: the checkout may take only \`persist-credentials\` and may name no pull request" "$WORK/out")"
refused_in dependabot-queue.yml "the checkout of another repository" "spec['jobs']['queue']['steps'][0]['with']['repository'] = 'other/repo'"
check "...which says the checkout takes only persist-credentials" 1 "$(grep -cF "may name no pull request" "$WORK/out")"
refused_in dependabot-queue.yml "a pull request in the environment of the checkout" "spec['jobs']['queue']['steps'][0]['env'] = {'R': '\${{ github.event.pull_request.head.sha }}'}"
check "...which says the checkout may name no pull request" 1 "$(grep -cF "may name no pull request" "$WORK/out")"
# The queue is started by the schedule and by hand, and by nothing else.
refused_in dependabot-queue.yml "a pull request trigger added to the queue" "spec[True]['pull_request'] = None"
check "...which says the triggers are only the two named" 1 "$(grep -cF "the triggers of dependabot-queue.yml may be only" "$WORK/out")"
# The job that holds the app's key cannot mint an OIDC token or an attestation.
refused_in dependabot-queue.yml "an OIDC token minted by the queue job" "spec['jobs']['queue']['permissions']['id-token'] = 'write'"
check "...which says the job may not mint a token" 1 "$(grep -cF "job \`queue\`: holds the app's private key and may not mint a token" "$WORK/out")"
refused_in dependabot-queue.yml "attestations: write next to the queue's two permissions" "spec['jobs']['queue']['permissions']['attestations'] = 'write'"
check "...which says the job may not mint a token, for the attestation" 1 "$(grep -cF "job \`queue\`: holds the app's private key and may not mint a token" "$WORK/out")"
refused_in dependabot-queue.yml "write-all as the permissions of the queue job" "spec['jobs']['queue']['permissions'] = 'write-all'"
check "...which says the job holds other permissions" 1 "$(grep -cF "holds permissions other than" "$WORK/out")"
check "...and says the job may not mint a token" 1 "$(grep -cF "job \`queue\`: holds the app's private key and may not mint a token" "$WORK/out")"
refused_in dependabot-queue.yml "the app's key in the environment of the queue job" "spec['jobs']['queue']['env'] = {'K': '\${{ secrets.PODUP_BOT_PRIVATE_KEY }}'}"
check "...which says the key is read outside the minting step" 1 "$(grep -cF "reads the app's private key outside the step that mints the token" "$WORK/out")"
refused_in dependabot-queue.yml "the consumer taking the token through its with" "step('queue', 'Carry security updates')['with'] = {'token': '\${{ steps.app.outputs.token }}'}"
check "...which names the steps context outside GH_TOKEN, for the consumer's with" 1 "$(grep -cF "reads the steps context outside \`GH_TOKEN\` of \`Carry security updates to develop\`" "$WORK/out")"
refused_in dependabot-queue.yml "the minting step without its with" "del step('queue', 'Mint a token')['with']"
check "...which says each of the four inputs is lacking" 4 "$(grep -cF "the \`with:\` of the step that mints the app's token lacks" "$WORK/out")"
refused_in dependabot-queue.yml "the minting action in capitals" "step('queue', 'Mint a token')['uses'] = 'ACTIONS/CREATE-GITHUB-APP-TOKEN@acaece7d8da19e4b5d04e168913c70a76932682e'"
check "...which says the step is not the pinned commit" 1 "$(grep -cF "job \`queue\`: the step that mints the app's token is not \`actions/create-github-app-token@acaece7d8da19e4b5d04e168913c70a76932682e\`" "$WORK/out")"
refused_in dependabot-queue.yml "the queue job under environment release" "spec['jobs']['queue']['environment'] = 'release'"
check "...which says the key is read without its environment" 1 "$(grep -cF "reads the app's private key without \`environment: dependabot-queue\`" "$WORK/out")"
refused_in dependabot-queue.yml "the checkout with persist-credentials as a string" "spec['jobs']['queue']['steps'][0]['with']['persist-credentials'] = 'false'"
check "...which says the checkout keeps its credentials" 1 "$(grep -cF "keeps its credentials" "$WORK/out")"
refused_in dependabot-queue.yml "on given as the bare word pull_request" "spec[True] = 'pull_request'"
check "...which says the triggers are only the two named" 1 "$(grep -cF "the triggers of dependabot-queue.yml may be only" "$WORK/out")"
accepted_in dependabot-queue.yml "on given as the bare word schedule" "spec[True] = 'schedule'"
refused_in dependabot-queue.yml "on given as an empty mapping" "spec[True] = {}"
check "...which says the triggers are only the two named, for the empty mapping" 1 "$(grep -cF "the triggers of dependabot-queue.yml may be only" "$WORK/out")"
refused_in dependabot-queue.yml "a scalar in the list of steps of the queue" "spec['jobs']['queue']['steps'].append('x')"
check "...which says steps is not a list of mappings, in one line" 1 "$(grep -cF "\`steps\` is not a list of mappings" "$WORK/out")"
check "...and only one error line of the file" 1 "$(grep -c '^::error file=' "$WORK/out")"
check "...and no traceback" 0 "$(grep -c Traceback "$WORK/out")"
refused_in dependabot-queue.yml "a workflow without jobs" "spec.pop('jobs')"
check "...which says the workflow has no jobs mapping, in one line" 1 "$(grep -cF "the workflow has no \`jobs\` mapping" "$WORK/out")"
check "...and only one error line of the file" 1 "$(grep -c '^::error file=' "$WORK/out")"
check "...and no traceback" 0 "$(grep -c Traceback "$WORK/out")"
refused_in dependabot-queue.yml "the workflow emptied, so that it loads as nothing" "text = ''"
check "...which says the workflow is not a mapping, in one line" 1 "$(grep -cF "the workflow is not a mapping" "$WORK/out")"
check "...and only one error line of the file" 1 "$(grep -c '^::error file=' "$WORK/out")"
check "...and no traceback" 0 "$(grep -c Traceback "$WORK/out")"
nonutf="$(mktemp -d "$WORK/nonutf.XXXXXX")"
cp -R "$WORKFLOWS/." "$nonutf/"
printf '\377' >>"$nonutf/dependabot-queue.yml"
python3 "$GATE" "$nonutf" >"$WORK/out" 2>&1
status=$?
check "a workflow ending in a byte that is not UTF-8 is refused" 1 "$status"
check "...as one error line of its file" 1 "$(grep -c '^::error file=' "$WORK/out")"
check "...and no traceback" 0 "$(grep -c Traceback "$WORK/out")"
refused_in dependabot-queue.yml "the minting step deleted from the queue" "spec['jobs']['queue']['steps'].pop(1)"
check "...which says the job has no step that mints, and must have exactly one" 1 "$(grep -cF "job \`queue\`: has 0 steps that mint the app's token, and must have exactly one" "$WORK/out")"
refused_in dependabot-queue.yml "a workflow whose whole content is a list" "text = '- a\n'"
check "...which says the workflow is not a mapping, in one line" 1 "$(grep -cF "the workflow is not a mapping" "$WORK/out")"
check "...and only one error line of the file" 1 "$(grep -c '^::error file=' "$WORK/out")"
check "...and no traceback" 0 "$(grep -c Traceback "$WORK/out")"
refused_in dependabot-queue.yml "jobs given as an empty list" "text = 'on: push\njobs: []\n'"
check "...which says the workflow has no jobs mapping, in one line" 1 "$(grep -cF "the workflow has no \`jobs\` mapping" "$WORK/out")"
check "...and only one error line of the file" 1 "$(grep -c '^::error file=' "$WORK/out")"
refused_in dependabot-queue.yml "on given with no event under it" "spec[True] = None"
check "...which says the triggers are only the two named, for no event" 1 "$(grep -cF "the triggers of dependabot-queue.yml may be only" "$WORK/out")"
refused_in dependabot-queue.yml "an unbraced if reading the steps context before the consumer" "before('queue', 'Carry security updates', {'name': 'Gate', 'if': 'steps.app.outputs.token', 'run': 'true'})"
check "...which names the steps context outside GH_TOKEN, for the unbraced if" 1 "$(grep -cF "reads the steps context outside \`GH_TOKEN\` of \`Carry security updates to develop\`" "$WORK/out")"
refused_in dependabot-queue.yml "permissions of the workflow given as a list" "spec['permissions'] = ['x']"
check "...which says the workflow's permissions is neither a mapping nor a word" 1 "$(grep -cF "the workflow's \`permissions\` is neither a mapping nor a word" "$WORK/out")"
refused_in dependabot-queue.yml "a job whose name is a number" "spec['jobs'] = {1: {'runs-on': 'x'}}"
check "...which says a job name is not a string, in one line" 1 "$(grep -cF "a job name is not a string" "$WORK/out")"
check "...and only one error line of the file" 1 "$(grep -c '^::error file=' "$WORK/out")"
refused_in dependabot-queue.yml "the steps context in the job-level env of the queue" "spec['jobs']['queue']['env'] = {'T': '\${{ steps.app.outputs.token }}'}"
check "...which names the steps context outside GH_TOKEN, for the job-level env" 1 "$(grep -cF "reads the steps context outside \`GH_TOKEN\` of \`Carry security updates to develop\`" "$WORK/out")"
refused_in dependabot-queue.yml "a minting step with a numeric key beside string keys" "step('queue', 'Mint a token')[1] = 'x'; step('queue', 'Mint a token')['env'] = {}"
check "...which the gate reports as an error of the file, not a traceback" 1 "$(grep -cF "the gate cannot read this file: TypeError" "$WORK/out")"
check "...and only one error line of the file" 1 "$(grep -c '^::error file=' "$WORK/out")"
check "...and no traceback" 0 "$(grep -c Traceback "$WORK/out")"
refused_in dependabot-queue.yml "the with of the minting step given as a word" "step('queue', 'Mint a token')['with'] = 'x'"
check "...which says each of the four inputs is lacking" 4 "$(grep -cF "the \`with:\` of the step that mints the app's token lacks" "$WORK/out")"
check "...and no traceback" 0 "$(grep -c Traceback "$WORK/out")"
# A duplicate key is named as an error of the file, not a traceback.
refused_in dependabot-queue.yml "a duplicate key in the minting step" "text = open(path).read().replace('          permission-pull-requests: write\n', '          permission-pull-requests: write\n        with:\n          app-id: x\n', 1)"
check "...which is reported as an error of the file" 1 "$(grep -c "^::error file=.*dependabot-queue.yml::.*duplicate key" "$WORK/out")"
check "...and no traceback" 0 "$(grep -c Traceback "$WORK/out")"

# The queue job runs from main alone, holds exactly its two permissions, and every action of it is pinned by hash
# and of the actions owner. The checkout keeps no credentials.
refused_in dependabot-queue.yml "the ref guard of the queue job taken off" "del spec['jobs']['queue']['if']"
check "...which says the job runs only from main" 1 "$(grep -cF "job \`queue\`: runs without \`if: github.ref == 'refs/heads/main'\`" "$WORK/out")"
refused_in dependabot-queue.yml "the ref guard of the queue job moved to develop" "spec['jobs']['queue']['if'] = \"github.ref == 'refs/heads/develop'\""
check "...which says the same for develop" 1 "$(grep -cF "job \`queue\`: runs without \`if: github.ref == 'refs/heads/main'\`" "$WORK/out")"
refused_in dependabot-queue.yml "a permission added to the queue job" "spec['jobs']['queue']['permissions']['pull-requests'] = 'write'"
check "...which says the job holds other permissions" 1 "$(grep -cF "holds permissions other than" "$WORK/out")"
refused_in dependabot-queue.yml "the checkout written without its ref" "spec['jobs']['queue']['steps'][0]['uses'] = 'actions/checkout'"
check "...which says the action is not pinned by hash" 1 "$(grep -cF "is an action without a pin by hash, or of another owner than \`actions\`" "$WORK/out")"
refused_in dependabot-queue.yml "the checkout of another owner" "spec['jobs']['queue']['steps'][0]['uses'] = 'someone/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1'"
check "...which says the owner is not actions" 1 "$(grep -cF "of another owner than \`actions\`" "$WORK/out")"
refused_in dependabot-queue.yml "the checkout pinned to a tag" "spec['jobs']['queue']['steps'][0]['uses'] = 'actions/checkout@v7'"
check "...which says it is not pinned by hash" 1 "$(grep -cF "without a pin by hash" "$WORK/out")"
refused_in dependabot-queue.yml "the checkout that keeps its credentials" "spec['jobs']['queue']['steps'][0]['with']['persist-credentials'] = True"
check "...which says the credentials may not be kept" 1 "$(grep -cF "keeps its credentials" "$WORK/out")"
accepted_in dependabot-queue.yml "the environment written as a mapping with its name" "spec['jobs']['queue']['environment'] = {'name': 'dependabot-queue'}"
refused_in dependabot-queue.yml "a second secret that begins like the key" "step('queue', 'Carry security updates')['env']['OTHER'] = '\${{ secrets.PODUP_BOT_PRIVATE_KEY2 }}'"
check "...which says only the app's key may be read" 1 "$(grep -cF "reads a secret other than \`PODUP_BOT_PRIVATE_KEY\`" "$WORK/out")"
refused_in dependabot-queue.yml "the minting step without an id" "del step('queue', 'Mint a token')['id']"
check "...which says the minting step has no id" 1 "$(grep -cF "the step that mints the app's token has no \`id\`" "$WORK/out")"
refused_in dependabot-queue.yml "the minting step with continue-on-error" "step('queue', 'Mint a token')['continue-on-error'] = True"
check "...which says the step may not set it" 1 "$(grep -cF "the step that mints the app's token has \`continue-on-error\`, which it may not" "$WORK/out")"
accepted_in dependabot-queue.yml "the triggers written as a list of the two named" "spec[True] = ['schedule', 'workflow_dispatch']"
refused_in dependabot-queue.yml "a list of triggers with a pull request" "spec[True] = ['schedule', 'pull_request']"
check "...which says the triggers are only the two named, as a list" 1 "$(grep -cF "the triggers of dependabot-queue.yml may be only" "$WORK/out")"
# Two files, each with its own duplicated key: each is named by its own error line, and no traceback.
rm -rf "$WORK/dup" && mkdir -p "$WORK/dup" && cp -R "$WORKFLOWS/." "$WORK/dup/"
printf 'name: one\nname: two\n' >>"$WORK/dup/dependabot-queue.yml"
printf 'name: one\nname: two\n' >>"$WORK/dup/release.yml"
python3 "$GATE" "$WORK/dup" >"$WORK/dup.out" 2>&1
check "two files with a duplicated key each give their own error line" 2 "$(grep -c "^::error file=.*::.*duplicate key" "$WORK/dup.out")"
check "...and no traceback" 0 "$(grep -c Traceback "$WORK/dup.out")"

# The checkout of the queue carries persist-credentials: false, present and false, and nothing else.
refused_in dependabot-queue.yml "the checkout with persist-credentials left out" "del spec['jobs']['queue']['steps'][0]['with']['persist-credentials']"
check "...which says the checkout keeps its credentials" 1 "$(grep -cF "keeps its credentials" "$WORK/out")"
refused_in dependabot-queue.yml "the checkout without its with" "del spec['jobs']['queue']['steps'][0]['with']"
check "...which says the same" 1 "$(grep -cF "keeps its credentials" "$WORK/out")"
refused_in dependabot-queue.yml "the checkout with fetch-depth" "spec['jobs']['queue']['steps'][0]['with']['fetch-depth'] = 0"
check "...which says the checkout takes only persist-credentials" 1 "$(grep -cF "may take only \`persist-credentials\`" "$WORK/out")"
# A shape the gate does not read is one error line of its file, exit 1, and no traceback.
refused_in dependabot-queue.yml "a job that is null" "spec['jobs']['queue'] = None"
check "...which says the job is not a mapping, in one line" 1 "$(grep -cF "job \`queue\` is not a mapping" "$WORK/out")"
check "...and only one error line" 1 "$(grep -c '^::error' "$WORK/out")"
check "...and no traceback" 0 "$(grep -c Traceback "$WORK/out")"
refused_in dependabot-queue.yml "a workflow without on" "spec.pop(True, None); spec.pop('on', None)"
check "...which says it has no on" 1 "$(grep -cF "the workflow has no \`on:\`" "$WORK/out")"
check "...and only one error line" 1 "$(grep -c '^::error' "$WORK/out")"
refused_in dependabot-queue.yml "steps given as a word" "spec['jobs']['queue']['steps'] = 'x'"
check "...which says steps is not a list" 1 "$(grep -cF "\`steps\` is not a list of mappings" "$WORK/out")"
refused_in dependabot-queue.yml "permissions given as a list" "spec['jobs']['queue']['permissions'] = ['x']"
check "...which says permissions is neither a mapping nor a word" 1 "$(grep -cF "neither a mapping nor a word" "$WORK/out")"
# The token of the minting step reaches no other step, output, or variable, and the consumer is the one step that takes it.
refused_in dependabot-queue.yml "the minted token echoed by a step after the one that takes it" "spec['jobs']['queue']['steps'].append({'name': 'Leak', 'run': 'echo \"\${{ steps.app.outputs.token }}\" | base64'})"
check "...which names the steps context outside GH_TOKEN" 1 "$(grep -cF "reads the steps context outside \`GH_TOKEN\`" "$WORK/out")"
refused_in dependabot-queue.yml "the minted token in an output of the job" "spec['jobs']['queue']['outputs'] = {'token': '\${{ steps.app.outputs.token }}'}"
check "...which names the steps context outside GH_TOKEN, for the job" 1 "$(grep -cF "reads the steps context outside \`GH_TOKEN\`" "$WORK/out")"
refused_in dependabot-queue.yml "a second variable of the consumer taking the token" "step('queue', 'Carry security updates')['env']['X'] = '\${{ steps.app.outputs.token }}'"
check "...which names the steps context outside GH_TOKEN, for the consumer" 1 "$(grep -cF "reads the steps context outside \`GH_TOKEN\`" "$WORK/out")"
refused_in dependabot-queue.yml "the consumer reading another step's token" "step('queue', 'Carry security updates')['env']['GH_TOKEN'] = '\${{ steps.app2.outputs.token }}'"
check "...which says the consumer does not take the token" 1 "$(grep -cF "does not take the token in \`GH_TOKEN\`" "$WORK/out")"
refused_in dependabot-queue.yml "the consumer renamed" "step('queue', 'Carry security updates')['name'] = 'Carry renamed'"
check "...which says the one named step is missing" 1 "$(grep -cF "needs exactly one step named" "$WORK/out")"
refused_in dependabot-queue.yml "two steps with the consumer's name" "spec['jobs']['queue']['steps'].append(dict(step('queue', 'Carry security updates')))"
check "...which says exactly one such step" 1 "$(grep -cF "needs exactly one step named" "$WORK/out")"
# The minting step: no if:, and no step of the job reads the key but the one that mints.
refused_in dependabot-queue.yml "an if on the minting step" "step('queue', 'Mint a token')['if'] = \"github.ref == 'refs/heads/main'\""
check "...which says the step may not have if" 1 "$(grep -cF "the step that mints the app's token has \`if\`, which it may not" "$WORK/out")"
refused_in dependabot-queue.yml "a step whose if reads the key" "before('queue', 'Carry security updates', {'name': 'Gate', 'if': 'secrets.PODUP_BOT_PRIVATE_KEY', 'run': 'true'})"
check "...which says the key is read outside the minting step" 1 "$(grep -cF "reads the app's private key outside the step that mints the token" "$WORK/out")"
refused_in dependabot-queue.yml "secrets inherited by the queue job" "spec['jobs']['queue']['secrets'] = 'inherit'"
check "...which says the job holds the key" 1 "$(grep -cF "job \`queue\`: holds the key" "$WORK/out")"
refused_in dependabot-queue.yml "environment as a mapping with a second key" "spec['jobs']['queue']['environment'] = {'name': 'dependabot-queue', 'url': 'https://example.com'}"
check "...which says the environment is not the one named" 1 "$(grep -cF "reads the app's private key without \`environment: dependabot-queue\`" "$WORK/out")"
refused_in dependabot-queue.yml "a third action that takes the key" "before('queue', 'Carry security updates', {'name': 'Cache', 'uses': 'actions/cache@0000000000000000000000000000000000000001', 'with': {'token': '\${{ secrets.PODUP_BOT_PRIVATE_KEY }}'}})"
check "...which says the key is read outside the minting step" 1 "$(grep -cF "reads the app's private key outside the step that mints the token" "$WORK/out")"

refused_in dependabot-queue.yml "a ref guard that admits another branch too" "spec['jobs']['queue']['if'] = \"github.ref == 'refs/heads/main' || github.ref == 'refs/heads/evil'\""
check "...which says the job runs only from main" 1 "$(grep -cF "job \`queue\`: runs without \`if: github.ref == 'refs/heads/main'\`" "$WORK/out")"
refused_in dependabot-queue.yml "a ref guard written with braces" "spec['jobs']['queue']['if'] = \"\${{ github.ref == 'refs/heads/main' }}\""
check "...which says the job runs only from main, for the braces" 1 "$(grep -cF "job \`queue\`: runs without \`if: github.ref == 'refs/heads/main'\`" "$WORK/out")"
refused_in dependabot-queue.yml "a ref guard under a key GitHub does not read" "del spec['jobs']['queue']['if']; spec['jobs']['queue']['If'] = \"github.ref == 'refs/heads/main'\""
check "...which says the job runs only from main, for the spelling" 1 "$(grep -cF "job \`queue\`: runs without \`if: github.ref == 'refs/heads/main'\`" "$WORK/out")"
refused_in dependabot-queue.yml "the permissions of the queue job left to the workflow" "del spec['jobs']['queue']['permissions']"
check "...which says the job holds other permissions" 1 "$(grep -cF "holds permissions other than" "$WORK/out")"
refused_in dependabot-queue.yml "a permission of the queue job turned to write" "spec['jobs']['queue']['permissions']['contents'] = 'write'"
check "...which says the job holds other permissions, for the value" 1 "$(grep -cF "holds permissions other than" "$WORK/out")"
accepted_in dependabot-queue.yml "the triggers written under the quoted key on" "text = open(path).read().replace('on:\n', '\"on\":\n', 1)"
# The rules of the gate and the snapshot it is held to need the owner's approval, as the workflows do.
check "the checks of the gate name an owner in CODEOWNERS" 1 "$(grep -cE '^\.github/scripts/checks/[[:space:]]+@' "$HERE/.github/CODEOWNERS")"
check "and so does the snapshot of the wiring" 1 "$(grep -cE '^tests/scripts/shell/workflow_behaviour/ci_wiring/snapshot\.json[[:space:]]+@' "$HERE/.github/CODEOWNERS")"

echo
echo "$pass passed, $fail failed"
printf 'DONE %s %d %d\n' "${BASH_SOURCE[0]##*/}" "$pass" "$fail"
[ "$fail" -eq 0 ]
