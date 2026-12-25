#!/usr/bin/env python3
"""Regression guardrail for the jobs of release.yml that hold the signing key.

Usage: signing-key-isolation.py [WORKFLOW_DIR]
       signing-key-isolation.py --print-hashes [WORKFLOW_DIR]

Not a proof of security: a fixed definition and a tripwire on it. The jobs
`sign`, `sign-packages`, `seal`, `attest`, `attest-signatures` and `release` of release.yml are pinned whole. The SHA-256 of
each one's canonical JSON (the job as loaded, plus the workflow's `env`,
`defaults` and `permissions`, which apply to it) must equal the hash in
`release-pinned.txt`. Any change to any field of those jobs, a comment in a
`run:` included, fails until the hash is regenerated with `--print-hashes` in
the same pull request, which is where the whole diff of the job gets read.

A job that calls a workflow of the repository is pinned with the file it
calls: the call says nothing of what the called workflow does, so the hash
covers the call and that file, and a change inside it is a change of the job.
A pinned job whose called workflow is not there is a change as well.

Around that, in every workflow: the key (`secrets.GLYNDOR_RELEASE_ED25519_KEY`,
`toJSON(secrets)`, a computed `secrets[...]`, `secrets: inherit`) appears only
in `sign`, `sign-packages` and `seal` of release.yml, read inside a `${{ }}`
expression, and each of them declares `environment: release`, which the environment restricts
to `main` and the `v*` tags (where the secret is kept is the repository's setting, not this
file's); the job that writes the release (`release`) never holds it;
`id-token: write` and `attestations: write` only in `attest` and `attest-signatures`.

One exception, named in `APP_TOKEN_JOB`: the job `queue` of `dependabot-queue.yml` mints the token
of the repository's app. It reads `secrets.PODUP_BOT_PRIVATE_KEY` and no other secret, and only in the
`with:` of its one minting step, which is the action pinned to one commit with the inputs named in
`APP_TOKEN_WITH`. Only the step named in `TOKEN_CONSUMER` reads the steps context, in its `GH_TOKEN`.
The job runs under `environment: dependabot-queue` and only from `main` (its `if:`), holds exactly the
permissions it writes with, and each of its actions is pinned by hash and of the `actions` owner; it holds
no permission to mint an OIDC token or an attestation, and the workflow is started by its schedule and by hand only. Exit 0 or 1.
"""
import hashlib
import json
import os
import re
import sys

import yaml

sys.path.insert(0, ".github/scripts/lib")
import ci_yaml  # noqa: E402  (the one loader and enumerator; run from the repository root)

# Expression context names, function names and secret names are all case
# insensitive in GitHub Actions: `SECRETS.release_ed25519_key`, `tojson(secrets)`
# and `Secrets['Release_Ed25519_Key']` read the same secret as the canonical
# spelling, so the match has to be case insensitive too.
# Any use of the `secrets` context in an expression counts as reaching for the
# key, except the job token, which is not the signing key. The earlier pattern
# listed spellings of the key (`secrets.NAME`, `secrets['NAME']`,
# `toJSON(secrets)`) and every spelling it did not list got through, such as
# `toJSON((secrets))` or `secrets . NAME`. A job that has no business with the
# key has no business with the context either, so the pattern names the context
# and allows only the token. Names are matched without regard to case because
# GitHub Actions reads them that way.
KEY = re.compile(r"\bsecrets\b(?!\s*\.\s*GITHUB_TOKEN\b)", re.IGNORECASE)
EXPR = re.compile(r"\$\{\{(.*?)\}\}", re.S)
PINNED = ("sign", "sign-packages", "seal", "attest", "attest-signatures", "release")
# The jobs that sign and seal hold the key and have no right to write a release; the job that
# writes the release has the right and never sees the key. The two never meet in one job.
KEY_JOBS = ("sign", "sign-packages", "seal")
# The jobs that mint a token: one attests the binaries and the packages before they are signed, the
# other attests the signatures once they exist. Neither holds the key.
MINTERS = ("attest", "attest-signatures")
ENVIRONMENT = "release"
# The job that mints the token of the repository's own app holds that app's private key, and
# nothing else: the app is the credential that writes to a pull request, and the private key is
# the only way to mint its token. It is named here, in one file, and the rules below say which
# secret it may read, in which step, under which environment, and with which inputs.
APP_TOKEN_JOB = ("dependabot-queue.yml", "queue")
APP_TOKEN_SECRET = "PODUP_BOT_PRIVATE_KEY"
APP_TOKEN_ENVIRONMENT = "dependabot-queue"
# The job runs from `main` alone, and holds exactly the two permissions it writes with: its checkout reads,
# and its issue is written with its own token. Any other value of either is a change of the job.
APP_TOKEN_IF = "github.ref == 'refs/heads/main'"
APP_TOKEN_PERMISSIONS = {"contents": "read", "issues": "write"}
# Every action of that job is one of the `actions` owner, at a commit of 40 hexadecimal digits: no tag, no
# branch, and no other owner.
PINNED_ACTION = re.compile(r"actions/[A-Za-z0-9._-]+@[0-9a-f]{40}")
# The one action that mints the app's token, at the one commit this file names: a new commit of it is
# a change of this file, which the owner approves.
APP_TOKEN_USES = "actions/create-github-app-token@acaece7d8da19e4b5d04e168913c70a76932682e"
MINT_ACTION = re.compile(r"actions/create-github-app-token@", re.IGNORECASE)
# The inputs of the minting step, each with the one value it may have: the app, its key and the two
# permissions the queue writes with. No other input may be set, and none of these may be left out.
APP_TOKEN_WITH = {
    "app-id": "${{ vars.PODUP_BOT_APP_ID }}",
    "private-key": "${{ secrets.PODUP_BOT_PRIVATE_KEY }}",
    "permission-contents": "write",
    "permission-pull-requests": "write",
}
APP_TOKEN_STEP_KEYS = ("name", "id", "uses", "with")
# The step that takes the minted token, in its GH_TOKEN, and the only step of the job that reads the
# steps context.
TOKEN_CONSUMER = "Carry security updates to develop"
# The triggers the queue may have: its schedule and a start by hand.
APP_TOKEN_TRIGGERS = ("schedule", "workflow_dispatch")
CHECKOUT = re.compile(r"actions/checkout(@|$)", re.IGNORECASE)
STEPS = re.compile(r"\bsteps\b", re.IGNORECASE)
NAMED_KEY = re.compile(rf"\s*secrets\s*\.\s*{APP_TOKEN_SECRET}\s*", re.IGNORECASE)


def strings(value):
    """Every string in the parsed object, keys and values, as loaded.

    The check used to read a YAML dump of the job, and the dump writes a tab
    or a newline before `secrets` as the two characters backslash and t, which
    glues them to the word and hides it from a word boundary. The strings are
    read as the parser gives them instead.
    """
    if isinstance(value, str):
        yield value
    elif isinstance(value, dict):
        for k, v in value.items():
            yield from strings(k)
            yield from strings(v)
    elif isinstance(value, (list, tuple)):
        for item in value:
            yield from strings(item)


def holds_key(value):
    return any(KEY.search(e) for text in strings(value) for e in EXPR.findall(text))


def reads(value, pattern):
    """The expressions of a part of a job that reach what `pattern` matches.

    A condition (`if:`) is read by GitHub without braces, so it counts as an
    expression of its own.
    """
    found = [e for text in strings(value) for e in EXPR.findall(text) if pattern.search(e)]
    cond = value.get("if") if isinstance(value, dict) else None
    if isinstance(cond, str) and pattern.search(cond):
        found.append(cond)
    return found


def key_reads(value):
    return reads(value, KEY)


def without(mapping, *keys):
    return {k: v for k, v in mapping.items() if k not in keys}


def environment_name(job):
    """The environment of a job by its name: the plain string, or the mapping whose only key is `name`."""
    env = job.get("environment")
    if isinstance(env, dict):
        return env.get("name") if set(env) == {"name"} else None
    return env


def app_token_offenses(name, job):
    """What is wrong with the job that mints the app's token, in the order the rule names it.

    The job reads one secret, the app's private key, and only in the `with:` of its one minting step,
    which is pinned to APP_TOKEN_USES and carries exactly the inputs of APP_TOKEN_WITH. The step named
    TOKEN_CONSUMER takes the token in its GH_TOKEN, and nothing else reads the steps context. [] when
    the job is as described.
    """
    reads_of_key = key_reads(job)
    if not all(NAMED_KEY.fullmatch(e) for e in reads_of_key):
        return [f"job `{name}`: reads a secret other than `{APP_TOKEN_SECRET}`"]
    steps = job.get("steps") or []
    mints = [s for s in steps if isinstance(s, dict) and MINT_ACTION.match(str(s.get("uses", "")))]
    if len(mints) != 1:
        return [f"job `{name}`: has {len(mints)} steps that mint the app's token, and must have exactly one"]
    mint = mints[0]
    found = []
    if mint.get("uses") != APP_TOKEN_USES:
        found.append(f"job `{name}`: the step that mints the app's token is not `{APP_TOKEN_USES}`")
    for key in sorted(set(mint) - set(APP_TOKEN_STEP_KEYS)):
        found.append(f"job `{name}`: the step that mints the app's token has `{key}`, which it may not")
    if not isinstance(mint.get("id"), str):
        found.append(f"job `{name}`: the step that mints the app's token has no `id`")
    given = mint.get("with") if isinstance(mint.get("with"), dict) else {}
    for key in sorted(set(given) | set(APP_TOKEN_WITH)):
        if key not in APP_TOKEN_WITH:
            found.append(f"job `{name}`: the `with:` of the step that mints the app's token sets `{key}`, which it may not")
        elif key not in given:
            found.append(f"job `{name}`: the `with:` of the step that mints the app's token lacks `{key}`")
        elif given[key] != APP_TOKEN_WITH[key]:
            found.append(f"job `{name}`: the `with:` of the step that mints the app's token gives `{key}` other than `{APP_TOKEN_WITH[key]}`")
    # The key is read in the `with:` of the minting step, and in no other part of the job.
    parts = [without(job, "steps")] + [without(s, "with") if s is mint else s for s in steps]
    if any(key_reads(p) for p in parts):
        found.append(f"job `{name}`: reads the app's private key outside the step that mints the token")
    if reads_of_key and environment_name(job) != APP_TOKEN_ENVIRONMENT:
        found.append(f"job `{name}`: reads the app's private key without `environment: {APP_TOKEN_ENVIRONMENT}`")
    if job.get("if") != APP_TOKEN_IF:
        found.append(f"job `{name}`: runs without `if: {APP_TOKEN_IF}`")
    if job.get("permissions") != APP_TOKEN_PERMISSIONS:
        found.append(f"job `{name}`: holds permissions other than {APP_TOKEN_PERMISSIONS}")
    for s in steps:
        if isinstance(s, dict) and "uses" in s and not PINNED_ACTION.fullmatch(str(s["uses"])):
            found.append(f"job `{name}`: `{s['uses']}` is an action without a pin by hash, or of another owner than `actions`")
    # The token is taken by one step, in its GH_TOKEN, and only that step reads the steps context.
    consumers = [s for s in steps if isinstance(s, dict) and s.get("name") == TOKEN_CONSUMER]
    consumer = consumers[0] if len(consumers) == 1 else None
    env = consumer.get("env") if consumer is not None and isinstance(consumer.get("env"), dict) else {}
    if consumer is None:
        found.append(f"job `{name}`: needs exactly one step named `{TOKEN_CONSUMER}`, which takes the token")
    elif env.get("GH_TOKEN") != f"${{{{ steps.{mint.get('id')}.outputs.token }}}}":
        found.append(f"job `{name}`: `{TOKEN_CONSUMER}` does not take the token in `GH_TOKEN`")
    scan = [without(job, "steps")]
    for s in steps:
        if consumer is not None and s is consumer:
            scan += [without(s, "env"), without(env, "GH_TOKEN")]
        else:
            scan.append(s)
    if any(reads(p, STEPS) for p in scan):
        found.append(f"job `{name}`: reads the steps context outside `GH_TOKEN` of `{TOKEN_CONSUMER}`")
    # The checkout reads the default branch only: it names no ref, no repository and no pull request.
    for s in steps:
        if isinstance(s, dict) and CHECKOUT.match(str(s.get("uses", ""))):
            taken = s.get("with") if isinstance(s.get("with"), dict) else {}
            if set(taken) - {"persist-credentials"} or any("github.event.pull_request" in t for t in strings(s)):
                found.append(f"job `{name}`: the checkout may take only `persist-credentials` and may name no pull request")
            # Absent, the checkout keeps its credentials: the key must be there, and false.
            if taken != {"persist-credentials": False}:
                found.append(f"job `{name}`: the checkout keeps its credentials: it must carry `with: {{persist-credentials: false}}`")
    return found


def called_workflow(job, folder):
    """The workflow of the repository a job calls, or None when it calls none.

    The call says nothing of what the called workflow does, so the pin of the
    job has to cover the file it calls as well.
    """
    uses = job.get("uses")
    if not isinstance(uses, str) or not uses.startswith("./.github/workflows/"):
        return None
    # The file is read from the folder the caller is in, by its base name: the
    # call names it by its path in the repository.
    spec = ci_yaml.load(os.path.join(folder, os.path.basename(uses)))
    if not isinstance(spec, dict):
        return {}
    # YAML reads the key `on` as the boolean True, and a boolean key cannot be
    # sorted next to the string keys of the same object, so the keys of the
    # called file are named before it is written.
    return ci_yaml.normalize_pins({str(k): v for k, v in spec.items()})


def digest(spec, job, folder):
    shared = {k: spec.get(k) for k in ("env", "defaults", "permissions")}
    # The commit an action is pinned to is what Dependabot moves, so it is not part of the
    # definition held here; the action, that it is pinned and every other property are.
    blob = {"job": ci_yaml.normalize_pins(spec["jobs"][job]), "workflow": shared}
    called = called_workflow(spec["jobs"][job], folder)
    if called is not None:
        blob["called"] = called
    return hashlib.sha256(json.dumps(blob, sort_keys=True, separators=(",", ":"), default=str).encode()).hexdigest()


def job_hash(spec, job, folder):
    """The hash of a job, or None when the workflow it calls is not there.

    A pinned job whose called workflow is missing is a change of the job: the
    hash of what it called cannot be the one held.
    """
    try:
        return digest(spec, job, folder)
    except FileNotFoundError:
        return None


def pinned():
    lines = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "release-pinned.txt"))
    return dict(l.split() for l in lines if l.strip() and not l.startswith("#"))


def trigger_names(spec):
    """The names of the events a workflow starts by, whether `on:` is a mapping or a list or one name; None when it is none of these."""
    on = spec.get("on", spec.get(True))
    if isinstance(on, dict):
        names = list(on)
    elif isinstance(on, list):
        names = on
    else:
        names = [on]
    if not all(isinstance(n, str) for n in names):
        return None
    return set(names)


def shape_problem(spec):
    """What the gate cannot read in a loaded workflow, as one sentence; None when it reads it.

    Checked once, where the file is read: every rule below takes the shapes named here for granted.
    """
    if not isinstance(spec, dict):
        return "the workflow is not a mapping"
    if "on" not in spec and True not in spec:
        return "the workflow has no `on:`"
    if spec.get("permissions") is not None and not isinstance(spec.get("permissions"), (dict, str)):
        return "the workflow's `permissions` is neither a mapping nor a word"
    jobs = spec.get("jobs")
    if not isinstance(jobs, dict):
        return "the workflow has no `jobs` mapping"
    for name, job in jobs.items():
        if not isinstance(name, str):
            return "a job name is not a string"
        if not isinstance(job, dict):
            return f"job `{name}` is not a mapping"
        steps = job.get("steps")
        if steps is not None and not (isinstance(steps, list) and all(isinstance(s, dict) for s in steps)):
            return f"job `{name}`: `steps` is not a list of mappings"
        if job.get("permissions") is not None and not isinstance(job.get("permissions"), (dict, str)):
            return f"job `{name}`: `permissions` is neither a mapping nor a word"
    return None


def offenders(path):
    spec = ci_yaml.load(path)
    problem = shape_problem(spec)
    if problem is not None:
        return [f"::error file={path}::{problem}"]
    is_release = os.path.basename(path) == "release.yml"
    found = []
    if os.path.basename(path) == APP_TOKEN_JOB[0]:
        # YAML reads the key `on` as the boolean True, so both spellings of it are read.
        named = trigger_names(spec)
        if not named or named - set(APP_TOKEN_TRIGGERS):
            found.append("workflow: the triggers of dependabot-queue.yml may be only schedule and workflow_dispatch")
    if holds_key(spec.get("env") or {}):
        found.append("workflow: holds the key in its environment")
    for name, job in (spec.get("jobs") or {}).items():
        if (os.path.basename(path), name) == APP_TOKEN_JOB and job.get("secrets") != "inherit":
            found += app_token_offenses(name, job)
        elif (job.get("secrets") == "inherit" or holds_key(job)) and not (is_release and name in KEY_JOBS):
            found.append(f"job `{name}`: holds the key, which only {', '.join(f'`{k}`' for k in KEY_JOBS)} of release.yml may")
        if is_release and name in KEY_JOBS and holds_key(job) and job.get("environment") != ENVIRONMENT:
            found.append(f"job `{name}`: reads the key without `environment: {ENVIRONMENT}`")
        perms = job.get("permissions")
        if is_release and name in KEY_JOBS and (perms == "write-all" or (isinstance(perms, dict) and "write" in perms.values())):
            found.append(f"job `{name}`: holds the key and a permission to write, which are never in one job")
        grants = job.get("permissions", spec.get("permissions"))
        mints = grants == "write-all" or (isinstance(grants, dict) and "write" in (grants.get("id-token"), grants.get("attestations")))
        if is_release and mints and name not in MINTERS:
            found.append(f"job `{name}`: can mint a token, which only {', '.join(f'`{m}`' for m in MINTERS)} may")
        if mints and (os.path.basename(path), name) == APP_TOKEN_JOB:
            found.append(f"job `{name}`: holds the app's private key and may not mint a token")
    if is_release:
        want = pinned()
        folder = os.path.dirname(path)
        found += [f"job `{j}` changed: review the whole diff of the job (it is privileged) and regenerate "
                  "its hash with --print-hashes in the same pull request"
                  for j in PINNED if j not in spec["jobs"] or job_hash(spec, j, folder) != want.get(j)]
    return [f"::error file={path}::{f}" for f in found]


def main(argv):
    args = [a for a in argv[1:] if a != "--print-hashes"]
    root = args[0] if args else ".github/workflows"
    if "--print-hashes" in argv:
        path = f"{root}/release.yml"
        spec = ci_yaml.load(path)
        try:
            print("\n".join(f"{j} {digest(spec, j, os.path.dirname(path))}" for j in PINNED))
        except FileNotFoundError as e:
            print(f"signing-key-isolation: the workflow a pinned job calls is not there: {e.filename}", file=sys.stderr)
            return 2
        return 0
    files = ci_yaml.workflows_in(root)
    if not files:
        print(f"signing-key-isolation: no workflow under {root}", file=sys.stderr)
        return 2
    bad = []
    for f in files:
        try:
            bad += offenders(f)
        except yaml.YAMLError as e:
            # A file that does not load is named as an error of the file, as the other offences are.
            bad.append(f"::error file={f}::{' '.join(str(e).split())}")
        except Exception as e:  # any shape the rules do not read is one line of the file, never a traceback
            bad.append(f"::error file={f}::the gate cannot read this file: {type(e).__name__}: {' '.join(str(e).split())}")
    print("\n".join(bad) if bad else "signing-key-isolation: the pinned release jobs are unchanged.")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
