# The CI build stages a locked Cargo release build in /build/stage.
# Cargo's release profile already strips debug information.
%global debug_package %{nil}

Name:           peepers
Version:        %{snapshot_version}
Release:        1%{?dist}
Summary:        System monitor and task manager for Linux
License:        MIT
URL:            https://github.com/weegs710/peepers
Requires:       libwayland-client libxkbcommon libxkbcommon-x11 vulkan-loader libglvnd-egl libX11 libXcursor libXi
Recommends:     udisks2

%description
Watch, record, inspect and manage your Linux machine.

%install
mkdir -p %{buildroot}
cp -a /build/stage/. %{buildroot}/

%files
%{_bindir}/peepers
%{_datadir}/applications/peepers.desktop
%{_datadir}/icons/hicolor/512x512/apps/peepers.png
%{_datadir}/peepers/
%doc %{_docdir}/peepers/
%license %{_datadir}/licenses/peepers/LICENSE
