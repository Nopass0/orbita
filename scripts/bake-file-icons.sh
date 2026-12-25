#!/usr/bin/env bash
# Preserve the transparent borders around document and folder artwork.
set -euo pipefail
exec bash "$(dirname "$0")/bake-shell-icons.sh" files
