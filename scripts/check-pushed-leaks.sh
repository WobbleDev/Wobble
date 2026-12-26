#!/bin/sh
# Leak checks for commits about to be pushed. Called by .githooks/pre-push.
# Usage: check-pushed-leaks.sh <revision-range-args...>   (e.g. "<sha> --not --remotes")
# - gitleaks scan of the range (skipped with a warning if gitleaks is missing)
# - denylist check against a private local file, never committed. Path comes from
#   WOBBLE_DENYLIST, default ~/wobble-archive/move-denylist/denylist.txt.
#   Output is commit and file names plus counts only, never matched text.
rc=0

if command -v gitleaks >/dev/null 2>&1; then
	# What a merge adds by itself is shown too, but not what it brings in from either side.
	opts="--diff-merges=remerge $*"
	if ! gitleaks git --help >/dev/null 2>&1; then
		gitleaks detect --redact --no-banner --log-opts="$opts" || rc=1
	else
		gitleaks git --redact --no-banner --log-opts="$opts" || rc=1
	fi
else
	echo "pre-push: WARNING gitleaks not installed, skipping local secret scan (CI still runs it)." >&2
fi

deny="${WOBBLE_DENYLIST:-$HOME/wobble-archive/move-denylist/denylist.txt}"
if [ -f "$deny" ]; then
	node scripts/check-pushed-denylist.mjs "$deny" "$@" || rc=1
elif [ -n "$WOBBLE_DENYLIST" ] || [ -e "$HOME/wobble-archive" ]; then
	# This computer should have one, so its absence is a fault.
	echo "pre-push: the denylist is missing or cannot be reached. Restore it, or correct WOBBLE_DENYLIST." >&2
	rc=1
else
	echo "pre-push: WARNING denylist not found, skipping real-string check. Set WOBBLE_DENYLIST to enable." >&2
fi
exit $rc
