#!/usr/bin/env bash
# Called only after the complete matrix passes on trusted main.
set -euo pipefail
assets=$(realpath "${1:?usage: publish.sh ASSETS_DIRECTORY COMMIT}")
commit=${2:?usage: publish.sh ASSETS_DIRECTORY COMMIT}
: "${GH_REPO:?Set GH_REPO to owner/repository}"
python3 "$(dirname "$0")/downloads.py" "$assets" "$commit" --verify
files=(peepers-ubuntu-amd64.deb peepers-debian-amd64.deb peepers-fedora-x86_64.rpm
       peepers-arch-x86_64.pkg.tar.zst peepers-source.tar.gz source.json INSTALL.md SHA256SUMS)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if gh api "repos/$GH_REPO/releases/tags/development" > "$work/release.json" 2> "$work/error"; then
    python3 - "$work/release.json" <<'PY'
import json, sys
assert not json.load(open(sys.argv[1])).get('immutable', False), 'Rolling downloads need a mutable release'
PY
    relationship=$(gh api "repos/$GH_REPO/compare/development...$commit" --jq '.status')
    case "$relationship" in
        ahead|identical) ;;
        behind) echo 'A newer development build is already published; keeping it.'; exit 0 ;;
        *) echo "Refusing divergent development history: $relationship" >&2; exit 1 ;;
    esac
    # Checksums are uploaded last so interrupted updates remain detectable.
    for file in "${files[@]}"; do gh release upload development "$assets/$file" --clobber; done
    gh api --method PATCH "repos/$GH_REPO/git/refs/tags/development" -f sha="$commit" -F force=true > /dev/null
    gh release edit development --title 'Latest development build' --prerelease --latest=false \
        --notes-file "$assets/INSTALL.md" --draft=false
elif grep -Fq '(HTTP 404)' "$work/error"; then
    paths=()
    for file in "${files[@]}"; do paths+=("$assets/$file"); done
    gh release create development "${paths[@]}" --target "$commit" \
        --title 'Latest development build' --prerelease --latest=false --notes-file "$assets/INSTALL.md"
    # Recover a tag left behind by an interrupted initial publication as well.
    gh api --method PATCH "repos/$GH_REPO/git/refs/tags/development" -f sha="$commit" -F force=true > /dev/null
else
    cat "$work/error" >&2
    exit 1
fi
