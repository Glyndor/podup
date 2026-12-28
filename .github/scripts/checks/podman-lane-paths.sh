#!/usr/bin/env bash
#
# Usage: podman-lane-paths.sh CHANGED_FILES
# CHANGED_FILES is the non-empty, newline-separated git diff --name-only output.
# Exit 0 only when every path is outside the PR/merge-group VM execution.
# Other events always boot before this classifier is called. Unknown paths,
# malformed input and lane helpers fail closed.
set -uo pipefail

no() {
	echo "reaches the VM: $*" >&2
	exit 1
}

[ "$#" -eq 1 ] || no "usage: podman-lane-paths.sh CHANGED_FILES"
[ -n "$1" ] || no "empty diff"
while IFS= read -r f; do
	case "$f" in
		.github/workflows/podman-lane.yml | .github/podman_lane/*) no "$f" ;;
		.github/scripts/release/sign-requirements.txt) ;;
		# What the VM reads from here: the image fetcher, the coverage floor, and
		# the two helpers that decide whether it boots at all. Every other script
		# under checks/, ci/, hygiene/, hardening/ and release/ is something a CI job
		# runs, and nothing the VM does reads it. A directory nobody named stays
		# closed: an unknown path boots.
		.github/scripts/fedora_image/* | .github/scripts/podman_lane/*) no "$f" ;;
		.github/scripts/checks/is-version-bump.sh | .github/scripts/checks/podman-lane-paths.sh) no "$f" ;;
		.github/scripts/checks/* | .github/scripts/ci/* | .github/scripts/hygiene/* | .github/scripts/hardening/* | .github/scripts/release/*) ;;
		# What the CI reads and the VM never does: the helpers every check imports (ci_yaml), the scripts that
		# pack the release for the other distributions, and their tests.
		.github/scripts/lib/* | .github/scripts/packaging/* | tests/packaging/*) ;;
		# The configuration and the lists of the CI checks: actionlint's, and the exceptions of the folder
		# limit and of the banned vocabulary. The lists of the lane itself (.github/podman_lane/) boot it.
		.github/actionlint.yaml | .github/folder-limit-exceptions.txt | .github/vocabulary-exceptions.txt) ;;
		.github/scripts/*) no "$f" ;;
		*.md | docs/* | .github/ISSUE_TEMPLATE/* | LICENSE | .editorconfig) ;;
		.github/dependabot.yml | .github/CODEOWNERS) ;;
		fuzz/* | bench/* | tests/scripts/*) ;;
		# The proxy's own entry point, its integration tests and its container file are compiled only into the
		# proxy's package, never into podup. Its library is linked into podup, so the rest of egress/ boots.
		egress/src/main.rs | egress/tests/* | egress/Containerfile) ;;
		# The proxy's entry point, its integration tests and its container file are compiled only into the
		# filter's own package. The root package links its library (podup-ingress), so the rest of ingress/ boots.
		ingress/src/main.rs | ingress/tests/* | ingress/Containerfile) ;;
		# The image of that proxy is built by a workflow of its own, which the
		# VM does not read either.
		.github/workflows/egress-image.yml) ;;
		# The image of the filter is built by a workflow of its own, which the
		# VM does not read either.
		.github/workflows/ingress-image.yml) ;;
		# The VM runs two test binaries, `engine_integration` and
		# `integration_leak_scan`, and both live in tests/engine, which includes
		# nothing from the folders below (the shell test checks that). A change
		# confined to them cannot change what the VM observes.
		# The PHP example is read by an engine test that the VM runs (tests/engine/engine_integration/php_deployment.rs),
		# so a change to it boots the VM. It is listed before the exempt folder below, which keeps the rest of tests/fixtures.
		tests/fixtures/php-deployment/*) no "$f" ;;
		tests/cli/* | tests/compose/* | tests/fixtures/* | tests/hostile/* | tests/quadlet/* | tests/repository/*) ;;
		deny.toml | about.toml | about.hbs | debian/* | install.sh | install.ps1) ;;
		# Explicit names keep future workflows closed until their callers are reviewed.
		.github/workflows/asset-contract.yml) ;;
		.github/workflows/audit.yml) ;;
		.github/workflows/benchmark.yml) ;;
		.github/workflows/binary-budget.yml) ;;
		.github/workflows/ci.yml) ;;
		.github/workflows/commit-hygiene.yml) ;;
		.github/workflows/dco.yml) ;;
		.github/workflows/dependabot-security-watch.yml) ;;
		.github/workflows/debian-build.yml) ;;
		.github/workflows/fuzz.yml) ;;
		.github/workflows/installer-smoke.yml) ;;
		.github/workflows/line-limit.yml) ;;
		.github/workflows/lint-powershell.yml) ;;
		.github/workflows/lint-shell.yml) ;;
		.github/workflows/linux-hardening.yml) ;;
		.github/workflows/main-guard.yml) ;;
		.github/workflows/packaging-check.yml) ;;
		.github/workflows/pin-watch.yml) ;;
		.github/workflows/podman-lane-develop-nightly.yml) ;;
		.github/workflows/podman-watch.yml) ;;
		.github/workflows/release.yml) ;;
		.github/workflows/repository-health.yml) ;;
		.github/workflows/reusable-branch-health.yml) ;;
		.github/workflows/reusable-cancel-others.yml) ;;
		.github/workflows/reusable-dco.yml) ;;
		.github/workflows/reusable-deprecation-notices.yml) ;;
		.github/workflows/reusable-dependabot-freshness.yml) ;;
		.github/workflows/reusable-installer-contract.yml) ;;
		.github/workflows/reusable-line-limit.yml) ;;
		.github/workflows/reusable-main-guard.yml) ;;
		.github/workflows/reusable-powershell-ci.yml) ;;
		.github/workflows/reusable-release-attest-signatures.yml) ;;
		.github/workflows/reusable-release-build.yml) ;;
		.github/workflows/reusable-release-rehearsal.yml) ;;
		.github/workflows/reusable-release-verify.yml) ;;
		.github/workflows/reusable-rust-audit.yml) ;;
		.github/workflows/reusable-rust-ci.yml) ;;
		.github/workflows/reusable-rust-debian.yml) ;;
		.github/workflows/reusable-rust-fuzz.yml) ;;
		.github/workflows/reusable-rust-supply-chain.yml) ;;
		.github/workflows/reusable-schedule-freshness.yml) ;;
		.github/workflows/scheduled-retry.yml) ;;
		.github/workflows/dependabot-queue.yml) ;;
		.github/workflows/reusable-stop-on-failure.yml) ;;
		.github/workflows/reusable-shell-ci.yml) ;;
		.github/workflows/reusable-workflow-lint.yml) ;;
		.github/workflows/supply-chain.yml) ;;
		.github/workflows/update-from-previous.yml) ;;
		.github/workflows/windows-arm64.yml) ;;
		.github/workflows/workflow-lint.yml) ;;
		*) no "$f" ;;
	esac
done <<<"$1"

echo "nothing in this range can reach the VM"
