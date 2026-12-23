#!/bin/sh
# Get a fresh Ubuntu machine ready to run the checks. CI's Rust job takes the system packages
# from here; a cloud development machine runs the whole file once and is then saved as it is.
# Usage: scripts/linux-setup.sh [packages]
#   packages   install the system packages only
#
# The whole run also installs gitleaks (the pre-push hook uses it), runs `npm ci`, downloads the
# Rust packages and builds them ahead of time. A saved machine image must be ready in about five
# minutes, so the builds share a time budget: what does not fit is built by the first check instead.
set -eu
cd "$(dirname "$0")/.."
# Counted from the start, so a slow package mirror leaves less time for the builds.
deadline=$(($(date +%s) + ${WOBBLE_SETUP_BUDGET:-270}))

packages='libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev build-essential'
[ "${1:-}" = packages ] || packages="$packages gitleaks"
sudo=
[ "$(id -u)" = 0 ] || sudo=sudo
$sudo apt-get update
# shellcheck disable=SC2086
$sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y $packages
[ "${1:-}" = packages ] && exit 0

# No debug information in builds on this machine: the build folder is a third of the size and the
# first build much quicker. A panic still names its file and line.
cargo_config=${CARGO_HOME:-$HOME/.cargo}/config.toml
if [ ! -e "$cargo_config" ]; then
	mkdir -p "$(dirname "$cargo_config")"
	printf '[profile.dev]\ndebug = 0\n' >"$cargo_config"
fi

npm ci &
npm_job=$!
cargo fetch --locked
jobs=$(node scripts/rust-jobs.mjs)
# shellcheck disable=SC2086,SC2163
export $jobs

# Most useful first. A step that runs out of time or fails leaves what it built behind.
ahead() {
	left=$((deadline - $(date +%s)))
	if [ "$left" -le 0 ]; then
		echo "linux-setup: no time left for: $*"
	else
		timeout "$left" "$@" || echo "linux-setup: did not finish: $*"
	fi
}
ahead cargo test --no-run
ahead cargo build -p wobble-dev-shim
ahead cargo clippy --all-targets

wait "$npm_job"
