#!/usr/bin/env bash
set -euo pipefail
actionlint
shellcheck -x scripts/ci/*.sh
for script in scripts/ci/*.sh packaging/arch/PKGBUILD; do bash -n "$script"; done
