#!/usr/bin/env bash
# Build the committed source, then install into a separate, clean container.
set -euo pipefail
distro=${1:?usage: native.sh ubuntu|debian|fedora|arch OUTPUT_DIRECTORY}
output=${2:?usage: native.sh ubuntu|debian|fedora|arch OUTPUT_DIRECTORY}
root=$(git rev-parse --show-toplevel)
cd "$root"
# shellcheck source=scripts/ci/native-env
source scripts/ci/native-env
case "$distro" in
    ubuntu) image=$UBUNTU_IMAGE ;;
    debian) image=$DEBIAN_IMAGE ;;
    fedora) image=$FEDORA_IMAGE ;;
    arch) image=$ARCH_IMAGE ;;
    *) echo 'Expected ubuntu, debian, fedora or arch' >&2; exit 1 ;;
esac
mkdir -p "$output/input" "$output/downloads"
output=$(realpath "$output")
# Freeze the runner scripts too: local edits must not alter a running build.
mkdir -p "$output/runner/scripts"
cp -a scripts/ci "$output/runner/scripts/"
cp -a packaging "$output/runner/"
commit=$(git rev-parse HEAD)
git archive --format=tar.gz HEAD > "$output/input/source.tar.gz"
python3 - "$output/input" "$commit" <<'PY'
import hashlib, json, pathlib, subprocess, sys, tomllib
output = pathlib.Path(sys.argv[1])
manifest = tomllib.loads(subprocess.check_output(['git', 'show', 'HEAD:Cargo.toml'], text=True))
identity = {
    'commit': sys.argv[2],
    'version': manifest['workspace']['package']['version'],
    'revision': int(subprocess.check_output(['git', 'show', '-s', '--format=%ct', 'HEAD'])),
    'source_sha256': hashlib.sha256((output / 'source.tar.gz').read_bytes()).hexdigest(),
}
(output / 'source.json').write_text(json.dumps(identity, indent=2) + '\n')
PY
docker run --rm --platform linux/amd64 \
    -v "$output/runner:/source:ro" -v "$output/input:/input:ro" -v "$output/downloads:/output" \
    -e CI_JOBS="${CI_JOBS:-2}" -e RUST_TOOLCHAIN="$RUST_TOOLCHAIN" \
    "$image" bash /source/scripts/ci/build.sh "$distro"
docker run --rm --platform linux/amd64 \
    -v "$output/runner:/source:ro" -v "$output/downloads:/packages:ro" \
    "$image" bash /source/scripts/ci/install.sh "$distro"
