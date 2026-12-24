#!/bin/sh
# Run every e2e suite against one build: build the SPA and the dev shim once, then serve
# the prebuilt shim for each suite in turn (one fresh DB per suite, and one fresh DB per
# spec inside `isolated`). Chromium only; add WOBBLE_E2E_WEBKIT=1 for WebKit.
# Usage: scripts/e2e-all.sh [suite ...]   (default: isolated regular mapping ui)
# WOBBLE_E2E_FILES narrows a suite to named spec files (see playwright.config.ts).
set -eu
jobs=$(node "$(dirname "$0")/rust-jobs.mjs")
# shellcheck disable=SC2086,SC2163
export $jobs
# shellcheck source=heavy-lock.sh
. "$(dirname "$0")/heavy-lock.sh"
started_ms=$(($(date +%s) * 1000))
started_at=$(date -u +"%Y-%m-%dT%H:%M:%SZ")
suites=${*:-isolated regular mapping ui}
if [ "$suites" = mapping ] && [ -z "${WOBBLE_E2E_PORT:-}" ]; then
	# A focused map check must not require stopping the organizer's running app.
	port=$(node -e 'const net=require("node:net");const s=net.createServer();s.listen(0,"127.0.0.1",()=>{process.stdout.write(String(s.address().port));s.close()})')
else
	port=${WOBBLE_E2E_PORT:-4173}
fi

known="isolated regular mapping ui benchmark"
for suite in $suites; do
	case " $known " in
	*" $suite "*) ;;
	*) echo "Unknown e2e suite \"$suite\". Use one of: $known." >&2; exit 1 ;;
	esac
done

# Refuse a port someone else owns: adopting a foreign server would test the wrong build.
if node -e 'const net=require("node:net");const s=net.connect(Number(process.argv[1]),"127.0.0.1");s.on("connect",()=>{s.destroy();process.exit(0)});s.on("error",()=>process.exit(1))' "$port"; then
	echo "Port $port is already in use; refusing to adopt the existing server." >&2
	exit 1
fi

run_dir=${WOBBLE_E2E_RUN_DIR:-$(mktemp -d "${TMPDIR:-/tmp}/wobble-e2e-run.XXXXXX")}
mkdir -p "$run_dir"
export WOBBLE_E2E_RUN_DIR="$run_dir"
echo "Run directory: $run_dir"

db_prefix=${WOBBLE_E2E_DB:-}
if [ -n "$db_prefix" ]; then
	db_prefix=${db_prefix%.*}
fi
mkdir -p "$run_dir/db"

npm run build
export WOBBLE_E2E_REUSE_BUILD=1
needs_shim=0
for suite in $suites; do
	if [ "$suite" != ui ]; then
		needs_shim=1
		break
	fi
done
shim=
if [ "$needs_shim" -eq 1 ]; then
	cargo build -p wobble-dev-shim
	target_dir=$(cargo metadata --format-version 1 --no-deps | node -e 'process.stdout.write(JSON.parse(require("fs").readFileSync(0,"utf8")).target_directory)')
	shim="$target_dir/debug/wobble-dev-shim"
	export WOBBLE_E2E_SHIM="$shim"
fi

shim_pid=
stop_shim() {
	if [ -n "$shim_pid" ]; then
		kill "$shim_pid" 2>/dev/null || true
		wait "$shim_pid" 2>/dev/null || true
		shim_pid=
	fi
}
trap 'stop_shim; heavy_release' EXIT
# A signal ends the run; without the exit the shell would go on to the next suite.
trap 'exit 130' INT
trap 'exit 143' TERM

start_shim() {
	db=$1
	server_log=$2
	mkdir -p "$(dirname "$db")"
	rm -f "$db" "$db-shm" "$db-wal" "$db-journal"
	WOBBLE_DB_PATH="$db" WOBBLE_SHIM_PORT=$port WOBBLE_SYNC_FIXTURE=1 WOBBLE_STATIC_DIR=build "$shim" >"$server_log" 2>&1 &
	shim_pid=$!
	tries=0
	until curl -fs "http://127.0.0.1:$port/workers" >/dev/null 2>&1; do
		tries=$((tries + 1))
		if [ "$tries" -gt 60 ] || ! kill -0 "$shim_pid" 2>/dev/null; then
			echo "dev shim did not start" >&2
			tail -n 40 "$server_log" >&2 || true
			exit 1
		fi
		sleep 0.5
	done
}

failed=
for suite in $suites; do
	suite_dir="$run_dir/$suite"
	mkdir -p "$suite_dir"
	if [ -n "${WOBBLE_E2E_FLAKY:-}" ]; then flaky_flag=--pass-with-no-tests; else flaky_flag=; fi
	if [ "$suite" = ui ]; then
		printf '{}\n' >"$suite_dir/database.json"
		echo "== e2e suite: $suite"
		suite_started=$(date +%s)
		set +e
		# shellcheck disable=SC2086
		WOBBLE_E2E_PORT=${WOBBLE_E2E_UI_PORT:-4174} WOBBLE_E2E_SUITE=ui npx playwright test $flaky_flag
		status=$?
		set -e
	elif [ "$suite" = isolated ]; then
		# Each isolated spec owns its own fresh SQLite DB and shim instance.
		echo "== e2e suite: $suite"
		suite_started=$(date +%s)
		status=0
		isolated_specs=$(node --input-type=module -e '
			import { readdirSync, readFileSync } from "node:fs";
			import { uiSpecs } from "./e2e/ui-specs.ts";
			import { suiteSpecFiles } from "./scripts/verify-routing.ts";
			const json = (file) => JSON.parse(readFileSync(file, "utf8"));
			const config = { areas: json("e2e/areas.json"), suites: json("e2e/suites.json"), uiSpecs };
			const picked = JSON.parse(process.env.WOBBLE_E2E_FILES || "{}").isolated;
			const specs = picked ?? suiteSpecFiles("isolated", [], readdirSync("e2e"), config);
			process.stdout.write(specs.map((spec) => `e2e/${spec}`).join(" "));
		')
		printf '{"mode":"per-spec"}\n' >"$suite_dir/database.json"
		: >"$suite_dir/server.log"
		for spec in $isolated_specs; do
			base=$(basename "$spec" .spec.ts)
			if [ -n "$db_prefix" ]; then
				db="$db_prefix-isolated-$base.sqlite"
			else
				db="$run_dir/db/isolated-$base.sqlite"
			fi
			start_shim "$db" "$suite_dir/server-$base.log"
			echo "  -- isolated spec: $spec"
			# Only this spec gives each worker a server of its own.
			if [ "$base" = no-scroll-density ]; then spec_workers=2; else spec_workers=1; fi
			set +e
			# shellcheck disable=SC2086
			WOBBLE_E2E_WORKERS=${WOBBLE_E2E_WORKERS:-$spec_workers} WOBBLE_E2E_REUSE=1 WOBBLE_E2E_PORT=$port WOBBLE_E2E_SUITE=isolated WOBBLE_E2E_DB=$db npx playwright test $flaky_flag "$spec"
			spec_status=$?
			set -e
			stop_shim
			if [ -f "$suite_dir/results.json" ]; then
				mv "$suite_dir/results.json" "$suite_dir/results-$base.json"
			fi
			cat "$suite_dir/server-$base.log" >>"$suite_dir/server.log"
			if [ "$spec_status" -ne 0 ]; then status=1; fi
		done
		node -e '
			const fs = require("node:fs");
			const path = require("node:path");
			const dir = process.argv[1];
			const files = fs.readdirSync(dir).filter((f) => /^results-.+\.json$/.test(f)).sort();
			if (files.length === 0) process.exit(0);
			const merged = {
				config: {},
				suites: [],
				errors: [],
				stats: { startTime: null, duration: 0, expected: 0, skipped: 0, unexpected: 0, flaky: 0 }
			};
			for (const file of files) {
				const full = path.join(dir, file);
				const data = JSON.parse(fs.readFileSync(full, "utf8"));
				if (!Object.keys(merged.config).length && data.config) merged.config = data.config;
				if (Array.isArray(data.suites)) merged.suites.push(...data.suites);
				if (Array.isArray(data.errors)) merged.errors.push(...data.errors);
				if (data.stats) {
					if (data.stats.startTime && (!merged.stats.startTime || data.stats.startTime < merged.stats.startTime)) {
						merged.stats.startTime = data.stats.startTime;
					}
					merged.stats.duration += data.stats.duration ?? 0;
					merged.stats.expected += data.stats.expected ?? 0;
					merged.stats.skipped += data.stats.skipped ?? 0;
					merged.stats.unexpected += data.stats.unexpected ?? 0;
					merged.stats.flaky += data.stats.flaky ?? 0;
				}
				fs.unlinkSync(full);
			}
			fs.writeFileSync(path.join(dir, "results.json"), JSON.stringify(merged, null, 2) + "\n");
		' "$suite_dir"
	else
		if [ -n "$db_prefix" ]; then
			db="$db_prefix-$suite.sqlite"
		else
			db="$run_dir/db/$suite.sqlite"
		fi
		printf '{"path":"%s"}\n' "$db" >"$suite_dir/database.json"
		start_shim "$db" "$suite_dir/server.log"
		echo "== e2e suite: $suite"
		suite_started=$(date +%s)
		set +e
		# shellcheck disable=SC2086
		WOBBLE_E2E_REUSE=1 WOBBLE_E2E_PORT=$port WOBBLE_E2E_SUITE=$suite WOBBLE_E2E_DB=$db npx playwright test $flaky_flag
		status=$?
		set -e
		stop_shim
	fi
	suite_finished=$(date +%s)
	if [ -f "$suite_dir/results.json" ]; then
		node -e 'const fs=require("node:fs");const [resultsFile,summaryFile]=process.argv.slice(1);let summary={discovered:0,executed:0,skipped:0,failed:0,durationMs:0,status:"failed"};try{const stats=JSON.parse(fs.readFileSync(resultsFile,"utf8")).stats;summary={discovered:stats.expected+stats.unexpected+stats.flaky+stats.skipped,executed:stats.expected+stats.unexpected+stats.flaky,skipped:stats.skipped,failed:stats.unexpected,durationMs:stats.duration,status:stats.unexpected>0?"failed":"passed"};}catch{}fs.writeFileSync(summaryFile,JSON.stringify(summary)+"\n");' "$suite_dir/results.json" "$suite_dir/summary.json"
	else
		printf '{"discovered":0,"executed":0,"skipped":0,"failed":0,"durationMs":0,"status":"failed"}\n' >"$suite_dir/summary.json"
	fi
	if [ "$status" -ne 0 ]; then
		failed="$failed $suite"
	fi
	echo "== e2e suite: $suite exit=$status duration=$((suite_finished - suite_started))s"
done

finished_ms=$(($(date +%s) * 1000))
finished_at=$(date -u +"%Y-%m-%dT%H:%M:%SZ")
export RUN_DIR="$run_dir" RUN_SELECTION="$suites" RUN_STARTED_AT="$started_at" RUN_FINISHED_AT="$finished_at" RUN_STARTED_MS="$started_ms" RUN_FINISHED_MS="$finished_ms" RUN_PORT="$port" RUN_NODE_VERSION="$(node --version)" RUN_PLAYWRIGHT_VERSION="$(npx playwright --version 2>/dev/null | tr -d '\n')" RUN_REVISION="$(git rev-parse HEAD)"
node -e 'const fs=require("node:fs");const path=require("node:path");const env=process.env;const runDir=env.RUN_DIR;const selection=env.RUN_SELECTION.split(/\s+/).filter(Boolean);const suites=selection.map((suite)=>{const dir=path.join(runDir,suite);const read=(name,fallback)=>{try{return JSON.parse(fs.readFileSync(path.join(dir,name),"utf8"));}catch{return fallback;}};const summary=read("summary.json",{discovered:0,executed:0,skipped:0,failed:0,durationMs:0,status:"failed"});return{suite,status:summary.status,discovered:summary.discovered,executed:summary.executed,skipped:summary.skipped,failed:summary.failed,durationMs:summary.durationMs,database:read("database.json",{}).path||null,serverLog:path.join(dir,"server.log"),results:path.join(dir,"results.json"),summary:path.join(dir,"summary.json")};});const workers=env.WOBBLE_E2E_WORKERS?Number(env.WOBBLE_E2E_WORKERS):{regular:2,ui:env.CI?2:3,isolated:1};const manifest={revision:env.RUN_REVISION,selection,startedAt:env.RUN_STARTED_AT,finishedAt:env.RUN_FINISHED_AT,durationMs:Number(env.RUN_FINISHED_MS)-Number(env.RUN_STARTED_MS),versions:{node:env.RUN_NODE_VERSION,playwright:env.RUN_PLAYWRIGHT_VERSION},workers,port:Number(env.RUN_PORT),databases:Object.fromEntries(suites.map((entry)=>[entry.suite,entry.database])),suites,verdict:suites.every((entry)=>entry.status==="passed")?"passed":"failed"};const manifestFile=path.join(runDir,"manifest.json");fs.writeFileSync(manifestFile,JSON.stringify(manifest,null,2)+"\n");console.log("Manifest: "+manifestFile);'

if [ -n "$failed" ]; then
	echo "Failed suites:$failed" >&2
	exit 1
fi
