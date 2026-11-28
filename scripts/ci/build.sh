#!/usr/bin/env bash
set -euo pipefail
[[ -f /.dockerenv && $EUID == 0 ]] || { echo 'Run native.sh instead.' >&2; exit 1; }
distro=${1:?}
case "$distro" in
    ubuntu|debian)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update
        apt-get install -y --no-install-recommends build-essential pkg-config curl ca-certificates python3 \
            libwayland-dev libxkbcommon-dev libvulkan-dev
        ;;
    fedora)
        dnf install -y gcc gcc-c++ make pkgconf-pkg-config curl ca-certificates python3 \
            wayland-devel libxkbcommon-devel vulkan-loader-devel rpm-build
        ;;
    arch)
        pacman -Syu --noconfirm --needed base-devel curl ca-certificates python wayland libxkbcommon \
            vulkan-icd-loader
        ;;
    *) exit 1 ;;
esac
mkdir -p /build/src /build/stage
python3 - <<'PY'
import hashlib, json, pathlib, re
identity = json.loads(pathlib.Path('/input/source.json').read_text())
assert re.fullmatch(r'[0-9a-f]{40}', identity['commit'])
assert re.fullmatch(r'\d+\.\d+\.\d+', identity['version'])
assert isinstance(identity['revision'], int) and identity['revision'] > 0
assert hashlib.sha256(pathlib.Path('/input/source.tar.gz').read_bytes()).hexdigest() == identity['source_sha256']
# A sortable snapshot version, shared by all package formats.
pathlib.Path('/build/version').write_text(f"{identity['version']}+git{identity['revision']}.{identity['commit'][:12]}")
PY
tar -xzf /input/source.tar.gz -C /build/src
cd /build/src
curl --proto '=https' --tlsv1.2 --fail --silent --show-error https://sh.rustup.rs -o /build/rustup.sh
sh /build/rustup.sh -y --profile minimal --default-toolchain "$RUST_TOOLCHAIN" --no-modify-path
export PATH="/root/.cargo/bin:$PATH"
cargo build --locked --release -p peepers -j "${CI_JOBS:-2}"
install -Dm755 target/release/peepers /build/stage/usr/bin/peepers
install -Dm644 packaging/peepers.desktop /build/stage/usr/share/applications/peepers.desktop
install -Dm644 packaging/peepers.png /build/stage/usr/share/icons/hicolor/512x512/apps/peepers.png
install -Dm644 LICENSE /build/stage/usr/share/licenses/peepers/LICENSE
install -Dm644 docs/themes.md /build/stage/usr/share/doc/peepers/themes.md
for theme in packaging/themes/*.toml; do
    install -Dm644 "$theme" "/build/stage/usr/share/peepers/themes/$(basename "$theme")"
done
bash /source/scripts/ci/package.sh "$distro"
