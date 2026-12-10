#!/usr/bin/env bash
# Package /build/stage, populated by build.sh, with its checked source identity.
set -euo pipefail
[[ -f /.dockerenv && $EUID == 0 ]] || { echo 'Run native.sh instead.' >&2; exit 1; }
distro=${1:?}
version=$(cat /build/version)
case "$distro" in
    ubuntu|debian)
        # Discover ELF dependencies; explicitly include libraries opened with dlopen.
        mkdir -p /build/metadata/debian /build/stage/DEBIAN
        cd /build/metadata
        cp /source/packaging/debian/control debian/control
        dependencies=$(dpkg-shlibdeps -O /build/stage/usr/bin/peepers | sed 's/^shlibs:Depends=//')
        cat > /build/stage/DEBIAN/control <<EOF
Package: peepers
Version: $version-1
Architecture: amd64
Maintainer: Peepers contributors <weegs710@users.noreply.github.com>
Section: utils
Priority: optional
Depends: $dependencies, libwayland-client0, libxkbcommon0, libxkbcommon-x11-0, libvulkan1, libegl1, libx11-6, libxcursor1, libxi6
Recommends: udisks2
Homepage: https://github.com/weegs710/peepers
Description: System monitor and task manager for Linux
 Watch, record, inspect and manage your Linux machine.
EOF
        install -Dm644 /build/stage/usr/share/licenses/peepers/LICENSE /build/stage/usr/share/doc/peepers/copyright
        dpkg-deb --root-owner-group --build /build/stage "/output/peepers-$distro-amd64.deb"
        ;;
    fedora)
        rpmbuild -bb --define '_topdir /build/rpm' --define "snapshot_version $version" \
            /source/packaging/rpm/peepers.spec
        cp /build/rpm/RPMS/x86_64/peepers-*.rpm /output/peepers-fedora-x86_64.rpm
        ;;
    arch)
        pacman -S --noconfirm --needed libx11 libxcursor libxi libxkbcommon-x11 libglvnd
        useradd --create-home builder
        mkdir -p /build/arch
        cp /source/packaging/arch/PKGBUILD /build/arch/
        cp -a /build/stage /build/arch/stage
        sed -i "s/^pkgver=.*/pkgver=$version/" /build/arch/PKGBUILD
        chown -R builder:builder /build/arch
        cd /build/arch
        runuser -u builder -- makepkg --noconfirm
        cp peepers-*.pkg.tar.zst /output/peepers-arch-x86_64.pkg.tar.zst
        ;;
esac
cp /input/source.json "/output/source-$distro.json"
if [[ "$distro" == debian ]]; then cp /input/source.tar.gz /output/peepers-source.tar.gz; fi
