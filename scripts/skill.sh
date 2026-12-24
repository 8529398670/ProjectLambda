#!/usr/bin/env bash
# Link the skill for building apps into the skills folder of Claude, so that it is always the one
# of this copy of the host.
set -euo pipefail
skill="$( cd "$( dirname "${BASH_SOURCE[0]}" )/../skill/host-app" && pwd )"
link="$HOME/.claude/skills/host-app"

if [ -e "$link" ] && [ ! -L "$link" ]; then
	echo "error: $link is there already, and is not a link" >&2
	exit 1
fi
mkdir -p "$( dirname "$link" )"
ln -sfn "$skill" "$link"
# A link is only right on this machine, so a repo of skills must not take it.
if exclude="$( git -C "$HOME/.claude/skills" rev-parse --path-format=absolute --git-path info/exclude 2>/dev/null )"; then
	mkdir -p "$( dirname "$exclude" )"
	grep -qxF /host-app "$exclude" 2>/dev/null || echo /host-app >>"$exclude"
fi
echo "$link now leads to $skill"
