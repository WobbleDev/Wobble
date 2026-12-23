#!/bin/sh
# This repository is public, so every commit publishes its author and committer email. Both must be
# GitHub noreply addresses. Prints commit ids and "author" or "committer" only, never an address
# or a name. Called by the git hooks and by the `identity` job in CI.
# Usage: check-commit-identity.sh current            the identity the next commit would use
#        check-commit-identity.sh <rev-list args>    existing commits, e.g. "<base>..<head>"
export GIT_NO_REPLACE_OBJECTS=1

author_ok() {
	printf '%s\n' "$1" | grep -qiE '^[^@[:space:]]+@users\.noreply\.github\.com$'
}
# GitHub commits its merges and web edits as noreply@github.com. It is never an author.
committer_ok() {
	author_ok "$1" || [ "$1" = noreply@github.com ]
}
# Git's own errors here can quote the address it guessed from the computer, so drop them.
next_email() {
	git var "$1" 2>/dev/null | sed -n 's/^.*<\(.*\)>.*$/\1/p'
}
how_to_fix() {
	cat >&2 <<'MSG'
Set an identity for this repository only, using your noreply address from
https://github.com/settings/emails (it ends in @users.noreply.github.com):
  git config user.name "<your GitHub username>"
  git config user.email "<your noreply address>"
GIT_AUTHOR_EMAIL, GIT_COMMITTER_EMAIL, author.email and committer.email override user.email.
MSG
}

if [ "$1" = current ]; then
	wrong=
	author_ok "$(next_email GIT_AUTHOR_IDENT)" || wrong=author
	committer_ok "$(next_email GIT_COMMITTER_IDENT)" || wrong="${wrong:+$wrong and }committer"
	[ -z "$wrong" ] && exit 0
	echo "commit identity: refused, the $wrong email is not a GitHub noreply address." >&2
	how_to_fix
	echo "If you are amending a commit made with another address, add --reset-author." >&2
	exit 1
fi

commits=$(git rev-list "$@") || {
	echo "commit identity: could not list the commits to check." >&2
	exit 2
}
bad=0
for c in $commits; do
	wrong=
	author_ok "$(git log -1 --no-show-signature --format=%ae "$c")" || wrong=author
	committer_ok "$(git log -1 --no-show-signature --format=%ce "$c")" ||
		wrong="${wrong:+$wrong and }committer"
	if [ -n "$wrong" ]; then
		echo "commit identity: $c: the $wrong email is not a GitHub noreply address." >&2
		bad=$((bad + 1))
	fi
done
[ "$bad" -eq 0 ] && exit 0
echo "commit identity: $bad commit(s) refused." >&2
how_to_fix
echo "Then redo your own commits, for example:" >&2
echo "  git rebase -r origin/main --exec 'git commit --amend --no-edit --reset-author'" >&2
exit 1
