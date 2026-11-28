#!/usr/bin/env python3
"""Prepare or verify the complete, same-commit development download set."""

import argparse
import hashlib
import json
from pathlib import Path
import re


PACKAGES = {
    "ubuntu": "peepers-ubuntu-amd64.deb",
    "debian": "peepers-debian-amd64.deb",
    "fedora": "peepers-fedora-x86_64.rpm",
    "arch": "peepers-arch-x86_64.pkg.tar.zst",
}
ASSETS = [*PACKAGES.values(), "peepers-source.tar.gz", "source.json", "INSTALL.md"]


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def prepare(directory, commit):
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError("Expected a full commit hash")
    identities = [json.loads((directory / f"source-{distro}.json").read_text()) for distro in PACKAGES]
    identity = identities[0]
    if any(item != identity for item in identities) or identity["commit"] != commit:
        raise ValueError("Packages do not describe the same requested commit")
    for filename in PACKAGES.values():
        if (directory / filename).stat().st_size == 0:
            raise ValueError(f"Empty package: {filename}")
    if digest(directory / "peepers-source.tar.gz") != identity["source_sha256"]:
        raise ValueError("Source archive checksum mismatch")
    (directory / "source.json").write_text(json.dumps(identity, indent=2) + "\n")
    notes = f"""# Peepers development build

Commit: `{commit}`. These are development snapshots for x86_64 Linux.
Download the package matching your distribution and install it with:

| Distribution | Command |
| --- | --- |
| Ubuntu 24.04 | `sudo apt install ./peepers-ubuntu-amd64.deb` |
| Debian 13 | `sudo apt install ./peepers-debian-amd64.deb` |
| Fedora 45 | `sudo dnf install ./peepers-fedora-x86_64.rpm` |
| Arch Linux | `sudo pacman -U ./peepers-arch-x86_64.pkg.tar.zst` |

Launch **Peepers** from your application menu, or run `peepers`.
The packages include the launcher, icon and bundled themes. Drive health needs
udisks2; the Services and Users pages need systemd; tray and remote commands
need a session D-Bus. GPU drivers come from your distribution.

`SHA256SUMS` records the download checksums. With all assets downloaded, run
`sha256sum --check SHA256SUMS`. `source.json` records their source commit and
archive checksum. `peepers-source.tar.gz` contains the exact source checkout.
The existing Nix/Cachix installation remains available for x86_64 and aarch64.
"""
    (directory / "INSTALL.md").write_text(notes)
    (directory / "SHA256SUMS").write_text(
        "".join(f"{digest(directory / name)}  {name}\n" for name in ASSETS)
    )


def verify(directory, commit):
    identity = json.loads((directory / "source.json").read_text())
    if not re.fullmatch(r"[0-9a-f]{40}", commit) or identity["commit"] != commit:
        raise ValueError("Download identity differs from the requested commit")
    expected = "".join(f"{digest(directory / name)}  {name}\n" for name in ASSETS)
    if (directory / "SHA256SUMS").read_text() != expected:
        raise ValueError("Missing or incorrect download checksums")
    if digest(directory / "peepers-source.tar.gz") != identity["source_sha256"]:
        raise ValueError("Source archive checksum mismatch")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("commit")
    parser.add_argument("--verify", action="store_true")
    args = parser.parse_args()
    if args.verify:
        verify(args.directory, args.commit)
    else:
        prepare(args.directory, args.commit)
