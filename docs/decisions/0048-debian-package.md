# 0048. Ship one Debian package with each release

**Status:** Accepted; used by [Install Zino](../../openspec/changes/install-zino/proposal.md)

## Context

All three supported systems use `apt`. A copied binary leaves the account, the services, updates and removal to the operator. [ADR 0046](0046-release-process.md) builds the binary on Ubuntu 24.04, whose glibc 2.39 is older than that of every supported system. [ADR 0005](0005-native-configuration-dropins.md) mentions a command `zino install` that also adds the Samba include.

## Decision

- Build a `.deb` for amd64 and arm64 in the release workflow and attach it to the GitHub release, covered by the same checksums and attestation. Keep the archive for other systems.
- Build it with `debhelper` from the runner's Ubuntu archive. It generates the dependency on glibc and the scripts that create the account and start, restart and stop services. Our own scripts only add what is special to Zino: a check for a running long job, for an account `zino` that a person uses, and the removal of the metric history.
- The operator downloads a release and runs `apt install ./FILE`. Zino never checks for updates itself.
- Do not build `zino install` and `zino uninstall`. `apt` does that work, and the interface already shows the command for the Samba include.
- The [configurator](../FEATURES.md#configurator) prints the `apt` command and `/etc/default/zino`. It builds no packages.

## Alternatives

- **An apt repository on GitHub Pages** brings updates through `apt upgrade`. It needs a signing key in CI, which could then sign anything for every host, or a hardware key for each index. Reconsider it for 1.0.
- **`cargo-deb`** keeps everything in `Cargo.toml` and copies debhelper's scripts, but is another tool to pin and review in the release job.
- **`nfpm`** also builds RPMs, but leaves the service scripts and the glibc version to us. Reconsider it with the first RPM.
- **`dpkg-deb` alone** needs no tool, but every service script would be our own.
- **An install script through `curl | bash`**, as the Proxmox VE community scripts use, runs unseen as root and cannot be removed cleanly.
- **`zino install`** works on every distribution, but repeats what a package manager does, including the hard part of updates and removal.

## Consequences

Operators learn of an update from GitHub. The `debian/` directory adds a handful of files and a second place that names the version, filled from `Cargo.toml` at build time. A supported system with an older glibc than the runner would need another build.
