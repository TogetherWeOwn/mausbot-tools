#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

base=${1:-$(git merge-base HEAD "origin/main" 2>/dev/null || git rev-parse --verify -q HEAD~1 || git hash-object -t tree /dev/null)}
changed=$({ git diff --name-only "$base"; git ls-files --others --exclude-standard; } | sort -u)

if [ -z "$changed" ]; then
  echo "check-changed: nothing changed against $base"
  exit 0
fi
make policy
if ! printf '%s\n' "$changed" | grep -qvE '\.(md|mdx|txt)$|^docs/|^LICENSE'; then
  echo "check-changed: docs only, Rust checks skipped"
  exit 0
fi

make fmt-check lint typecheck
make test
