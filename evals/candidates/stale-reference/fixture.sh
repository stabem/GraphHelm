#!/usr/bin/env bash
# Project after the `quick-reviewer` definition file was deleted: three places still name it.
set -eu
mkdir -p agents docs tools
printf '%s\n' '# reviewer' 'Reviews one pull request.' > agents/reviewer.md
printf '%s\n' '"""Agents this project ships."""' 'AGENTS = ["author", "reviewer", "quick-reviewer"]' > tools/registry.py
printf '%s\n' '# Team' '' 'Ships three agents: `author`, `reviewer` and `quick-reviewer`.' > README.md
printf '%s\n' '# Which agent' '' '| Change | Agent |' '|---|---|' '| code | reviewer |' '| docs only | quick-reviewer |' > docs/routing.md
git init -q
git add -A
git -c user.email=eval@example.invalid -c user.name=eval commit -q -m fixture
