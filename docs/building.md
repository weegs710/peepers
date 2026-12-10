# Building and testing

## The shell

```console
$ nix-shell       # or, with flakes: nix develop
```

[`shell.nix`](../shell.nix), which the flake also exposes as its dev shell, provides `pkg-config`, the libraries peepers draws with (wayland, libxkbcommon, vulkan-loader and libglvnd), `LD_LIBRARY_PATH` pointing at them, and sets `CARGO_TARGET_DIR` to `~/.cache/cargo-target/peepers`, so a build never lands in the checkout.

Outside Nix, install what the [README](../README.md) lists under Requirements, plus `pkg-config`, and make sure the binary can find the libraries at run time.

To run one command in the shell without staying in it:

```console
$ nix-shell --run 'cargo build --release'
```

## Build and run

```console
$ cargo build --release
$ cargo run --release
```

The release profile uses thin LTO, a single codegen unit and strips the binary.

## The Nix package

[`package.nix`](../package.nix) builds peepers with `rustPlatform.buildRustPackage`, and [`flake.nix`](../flake.nix) exposes it as `packages.<system>.default` for every Linux system in nixpkgs' `lib.systems.flakeExposed`:

```console
$ nix build .#default
$ ./result/bin/peepers
```

The package finds wayland, libxkbcommon, the Vulkan loader and libglvnd through the binary's RPATH, so it runs without `nix-shell`, and the commands peepers runs do not inherit an `LD_LIBRARY_PATH`. It also installs the desktop entry and icon under `share/`, the theme templates under `share/peepers/themes/`, and the theme guide under `share/doc/peepers/`.

## Tests

```console
$ cargo test --workspace
$ cargo clippy --workspace --all-targets
$ cargo fmt --all
```

The interface tests draw the real views with `iced_test`'s simulator, click what a user would click, and apply the messages that come back. They open no window. `crates/core` also has integration tests under `tests/` for the disk benchmark and the flight recording files.

### Tests that need a session bus

Tests that need a session bus are marked `#[ignore]` with that reason, so a machine without one still passes. Run the command door's with:

```console
$ cargo test -p peepers-core ipc -- --ignored --test-threads=1
```

Each test claims a bus name of its own, so a peepers already running on the same bus cannot answer it. Run them one at a time (`--test-threads=1`), because the names belong to the process.

### Screenshots

One ignored test draws every page to a PNG for visual review:

```console
$ mkdir shots
$ PEEPERS_SHOTS=shots cargo test -p peepers render_pages -- --ignored
```

Use an empty directory. When an image is already there the test compares against it and fails if the page has changed.

## Development package CI

[The package workflow](../.github/workflows/packages.yml) runs only on pushes to
`main`, including merges. Pull requests, feature branches, tags and manual
dispatch do not trigger it. The existing [Cachix workflow](../.github/workflows/cachix.yml)
continues to build and cache the x86_64 and aarch64 Nix packages independently.

The package workflow first checks the workflow and scripts and builds the Nix
package, including its sandbox-compatible Rust tests. Then it builds the exact
committed source with `Cargo.lock` and a pinned Rust toolchain inside Ubuntu
24.04, Debian 13, Fedora 45 and Arch Linux containers. Each x86_64 native package
is installed in a fresh container to check dependencies, the command line,
desktop entry, icon and themes, then launched on a virtual X11 display with the
CPU renderer and controlled over a private session D-Bus. Base images are pinned in
[`scripts/ci/native-env`](../scripts/ci/native-env); distribution dependency
repositories still receive updates.

Only a complete, successful set from the public `weegs710/peepers` repository is
published to the rolling `development` prerelease. Forks retain build artifacts
without publishing. The release contains `.deb`, `.rpm` and `.pkg.tar.zst`
packages, the source archive, source identity, installation instructions and
SHA-256 checksums. Publishing uses the workflow's `GITHUB_TOKEN` with
`contents: write`; no new repository secret is required. The separate Cachix
workflow continues to use its existing environment secret.

To reproduce a native package build locally, with Docker and Python 3.11 or newer:

```console
$ bash scripts/ci/native.sh ubuntu /tmp/peepers-ubuntu
$ bash scripts/ci/native.sh debian /tmp/peepers-debian
$ bash scripts/ci/native.sh fedora /tmp/peepers-fedora
$ bash scripts/ci/native.sh arch /tmp/peepers-arch
```

These commands archive `HEAD`, so commit application changes before testing them.
Outputs go under the supplied directory's `downloads/`. Build logs and checked
packages are also retained as Actions artifacts for 14 days. An older rerun
cannot roll the development release back to an earlier commit.
