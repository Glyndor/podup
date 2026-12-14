"""The checks of the attestation of the signatures: the call in release.yml and the reusable it calls.

The job of release.yml is a caller: it names the reusable, what it waits for, when it runs, the
permissions it grants it and the tag, the commit and the version it hands it. The steps live in the
reusable, which holds no key and compiles nothing: it takes the signature artifacts into a directory
of its own, demands exactly the signatures the version is made of, and attests those files.

Read by wiring.py, which hands it the jobs of release.yml, the reusable and the directory the
signatures are gathered into.
"""
from rehearsal_job import uses

REUSABLE = "reusable-release-attest-signatures.yml"
# The job of release.yml that calls the reusable, field for field, minus its name.
CALL = {
    "needs": ["verify", "builds", "attest", "sign", "sign-packages"],
    "if": "${{ !inputs.dry_run }}",
    "permissions": {"contents": "read", "id-token": "write", "attestations": "write"},
    "uses": "./.github/workflows/" + REUSABLE,
    "with": {
        "tag": "${{ needs.verify.outputs.tag }}",
        "commit": "${{ needs.verify.outputs.commit }}",
        "version": "${{ needs.verify.outputs.version }}",
    },
}
# The three permissions that mint an attestation, and nothing else.
MINTING = {"contents": "read", "id-token": "write", "attestations": "write"}
# The directory the signature artifacts are taken into, one per artifact.
DOWNLOADED = "${{ runner.temp }}/downloaded"
# The step that gathers the signatures and demands the set of the version: its lines, in order.
CHECK_LINES = [
    "set -euo pipefail",
    'bash .github/scripts/release/check-artifact-dir.sh "$RUNNER_TEMP/downloaded" gather "$RUNNER_TEMP/signatures"',
    'bash .github/scripts/release/check-artifact-dir.sh "$RUNNER_TEMP/signatures" exact "$VERSION" signatures',
]
# The tag lookup of the job, which the other checks of the workflow look for in the same way.
TAG_CHECK = "refs/tags/${TAG}^{commit}"


def known_step(step):
    """A step the contract of the job names: the checkout, the two checks of the checkout, the download, the name
    check and the attestation. Anything else in the job is a step the contract does not know."""
    run = str(step.get("run", ""))
    return (uses(step, "actions/checkout") or uses(step, "download-artifact") or uses(step, "attest-build-provenance")
            or "check-artifact-dir.sh" in run or "git rev-parse HEAD" in run or (TAG_CHECK in run and "git fetch" in run))


def signature_attestation_problems(jobs, spec, sigs):
    """The problems of the attestation of the signatures, one message each.

    `jobs` are the jobs of release.yml, `spec` the reusable it calls and `sigs` the directory the
    signatures are gathered into."""
    out = []

    def bad(message):
        out.append(message)

    # The caller: the job of release.yml is the call the contract names, field for field.
    if {k: v for k, v in jobs["attest-signatures"].items() if k != "name"} != CALL:
        bad("`attest-signatures` is not the call the contract names: its needs, condition, permissions, workflow and inputs")
    # The reusable: it starts on a call with the tag, the commit and the version, and nothing else.
    on = spec.get(True) or spec.get("on") or {}
    call = on.get("workflow_call") or {}
    if list(on) != ["workflow_call"] or set(call.get("inputs", {})) != {"tag", "commit", "version"} or "secrets" in call:
        bad("the workflow of the signature attestation starts on something other than a call with the tag, the commit and the version")
    if spec.get("permissions") != {"contents": "read"} or "env" in spec:
        bad("the workflow of the signature attestation does not hold `contents: read` and nothing else at the top")
    if list(spec["jobs"]) != ["attest-signatures"]:
        bad("the workflow of the signature attestation has a job other than `attest-signatures`")
        return out
    job = spec["jobs"]["attest-signatures"]
    if job.get("permissions") != MINTING:
        bad("the job that attests the signatures holds other permissions than the three that mint an attestation")
    if "environment" in job or "uses" in job or "if" in job or any(w in str(spec) for w in ("secrets", "github.token", "GH_TOKEN")):
        bad("`attest-signatures` holds a key or runs in an environment")
    steps = job["steps"]
    # (a) One download, and it takes exactly the signatures, one directory per artifact, into the
    # directory of its own.
    downloads = [s for s in steps if uses(s, "download-artifact")]
    if len(downloads) != 1 or (downloads[0].get("with") or {}) != {"pattern": "sig-*", "path": DOWNLOADED}:
        bad("`attest-signatures` has more than one download, or its download takes other inputs")
    # (b) One attestation, of exactly the signatures of that directory and no other input.
    attests = [s for s in steps if uses(s, "attest-build-provenance")]
    if len(attests) != 1 or set(attests[0].get("with") or {}) != {"subject-path"} \
            or str((attests[0].get("with") or {}).get("subject-path", "")).strip() != sigs + "/*.sig":
        bad("`attest-signatures` attests more than once, or with other inputs")
    # (c) One name check, and it is exactly the commands that read the signature directory.
    checks = [s for s in steps if "check-artifact-dir.sh" in str(s.get("run", ""))]
    if len(checks) != 1 or [line.strip() for line in str(checks[0].get("run", "")).splitlines() if line.strip()] != CHECK_LINES \
            or (checks[0].get("env") or {}) != {"VERSION": "${{ inputs.version }}"}:
        bad("`attest-signatures` does not check the directory it attests, or checks it with another command")
    # (d) The download, the name check and the attestation run always, and the job may not fail on them.
    guarded = [s for s in steps if uses(s, "download-artifact") or uses(s, "attest-build-provenance") or "check-artifact-dir.sh" in str(s.get("run", ""))]
    if any("if" in s or s.get("continue-on-error") for s in guarded) or "continue-on-error" in job:
        bad("`attest-signatures` lets a download, the name check or the attestation be skipped or fail")
    # (e) The download comes first, the name check after it, and the attestation right after the name check.
    dl_i = next((i for i, s in enumerate(steps) if uses(s, "download-artifact")), None)
    ck_i = next((i for i, s in enumerate(steps) if "check-artifact-dir.sh" in str(s.get("run", ""))), None)
    at_i = next((i for i, s in enumerate(steps) if uses(s, "attest-build-provenance")), None)
    if None in (dl_i, ck_i, at_i) or not (dl_i < ck_i and at_i == ck_i + 1):
        bad("`attest-signatures` runs something between the name check and the attestation")
    # (f) No step but the ones the contract names.
    if not all(known_step(s) for s in steps):
        bad("`attest-signatures` has a step the contract does not know")
    # The signatures the job attests are the ones the signers upload.
    for jname in ("sign", "sign-packages"):
        for s in jobs[jname]["steps"]:
            if uses(s, "upload-artifact") and not str((s.get("with") or {}).get("name", "")).startswith("sig-"):
                bad(f"`{jname}` uploads a signature under a name `attest-signatures` does not download")
    return out
