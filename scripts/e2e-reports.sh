#!/bin/sh
# Collect each browser suite's text report into e2e-reports/, which CI scans and uploads when
# the e2e job fails. Only the JSON report leaves the runner, with its attachment lists removed.
# A full run (e2e-all.sh) writes test-results/run/<suite>/. The affected-area run (verify.mjs)
# writes test-results/verify/run-<time>/<check>/<suite>/, so its reports carry the check's name.
set -eu
mkdir -p e2e-reports
for f in test-results/run/*/results.json test-results/verify/run-*/*/*/results.json; do
	[ -e "$f" ] || continue
	suite_dir=$(dirname "$f")
	name=$(basename "$suite_dir")
	case $f in
	test-results/verify/*) name=$(basename "$(dirname "$suite_dir")")-$name ;;
	esac
	jq 'walk(if type == "object" and has("attachments") then .attachments = [] else . end)' \
		"$f" >"e2e-reports/$name.json" || true
done
