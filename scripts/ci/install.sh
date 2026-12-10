#!/usr/bin/env bash
set -euo pipefail
[[ -f /.dockerenv && $EUID == 0 ]] || { echo 'Run native.sh instead.' >&2; exit 1; }
distro=${1:?}
case "$distro" in
    ubuntu|debian)
        export DEBIAN_FRONTEND=noninteractive
        # Minimal images discard most documentation; check our full payload.
        printf 'path-include=/usr/share/doc/peepers/*\n' > /etc/dpkg/dpkg.cfg.d/zz-peepers-docs
        apt-get update
        apt-get install -y --no-install-recommends "/packages/peepers-$distro-amd64.deb"
        verification=$(dpkg --verify peepers)
        test -z "$verification" || { printf '%s\n' "$verification"; exit 1; }
        ;;
    fedora)
        # Fedora's minimal image sets tsflags=nodocs as well.
        dnf --setopt=tsflags= install -y /packages/peepers-fedora-x86_64.rpm
        rpm --verify peepers
        ;;
    arch)
        sed -i 's@usr/share/doc/\*@@g' /etc/pacman.conf
        pacman -Syu --noconfirm
        pacman -U --noconfirm /packages/peepers-arch-x86_64.pkg.tar.zst
        pacman -Qkk peepers
        ;;
    *) exit 1 ;;
esac
# Check before installing test tools that might hide a missing dependency.
libraries=$(ldd /usr/bin/peepers)
printf '%s\n' "$libraries"
if grep -F 'not found' <<< "$libraries"; then exit 1; fi
status=0
/usr/bin/peepers --ci-invalid-option > /tmp/peepers-cli.log 2>&1 || status=$?
test "$status" -eq 2
grep -F 'Usage: peepers' /tmp/peepers-cli.log
test -s /usr/share/applications/peepers.desktop
test -s /usr/share/icons/hicolor/512x512/apps/peepers.png
test -s /usr/share/licenses/peepers/LICENSE
test -s /usr/share/doc/peepers/themes.md
case "$distro" in
    ubuntu|debian) apt-get install -y --no-install-recommends python3 desktop-file-utils ;;
    fedora) dnf install -y python3 desktop-file-utils ;;
    arch) pacman -S --noconfirm --needed python desktop-file-utils ;;
esac
desktop-file-validate /usr/share/applications/peepers.desktop
# These are loaded dynamically, so ldd alone cannot check their packaging.
python3 - <<'PY'
import ctypes
from pathlib import Path
for theme in Path('/source/packaging/themes').glob('*.toml'):
    assert theme.read_bytes() == (Path('/usr/share/peepers/themes') / theme.name).read_bytes(), theme.name
for library in ('libwayland-client.so.0', 'libxkbcommon.so.0', 'libxkbcommon-x11.so.0', 'libvulkan.so.1', 'libEGL.so.1',
                'libX11.so.6', 'libXcursor.so.1', 'libXi.so.6'):
    ctypes.CDLL(library)
PY
case "$distro" in
    ubuntu|debian) apt-get install -y --no-install-recommends xvfb dbus-x11 fonts-dejavu-core ;;
    fedora) dnf install -y xorg-x11-server-Xvfb dbus-daemon dejavu-sans-fonts ;;
    arch) pacman -S --noconfirm --needed xorg-server-xvfb dbus ttf-dejavu ;;
esac
timeout 45s dbus-run-session -- bash /source/scripts/ci/launch.sh
