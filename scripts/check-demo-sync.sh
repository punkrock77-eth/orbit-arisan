#!/bin/sh
# frontend/index.html is the source; docs/index.html is the GitHub Pages copy.
# They must stay byte-identical. Run before committing demo changes.
set -eu
cd "$(dirname "$0")/.."
if cmp -s frontend/index.html docs/index.html; then
  echo "demo copies in sync"
else
  echo "demo copies differ: copy frontend/index.html to docs/index.html" >&2
  exit 1
fi
