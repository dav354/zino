# 0046. Prepare releases by hand, build them in CI

**Status:** Accepted

## Context

The maintainer signs every commit and tag with a hardware key, so CI must not create either. The [version rules](../../AGENTS.md#commits-changelog-and-semver) follow from the Conventional Commits. The crates stay unpublished. The binary links `libpam` and glibc dynamically and must run on Debian 13, Ubuntu 26.04 and Proxmox VE 9 without Nix.

## Decision

1. `just release` runs [git-cliff](../../cliff.toml) on a branch. It sets the next version in `Cargo.toml` and `Cargo.lock` and adds a section to `CHANGELOG.md`. The maintainer edits, signs and merges it like any change. The first version must be named.
2. The maintainer tags the merge on `main` with `git tag -s vVERSION` and pushes the tag.
3. The [release workflow](../../.github/workflows/release.yml) refuses a tag that GitHub cannot verify, that is not on `main` or that differs from the Cargo version. It repeats all checks, builds for x86_64 and aarch64, starts each binary in containers of the supported systems, packs it with the licence texts of everything linked into it, and creates a draft with checksums, a build attestation and the notes from the changelog.
4. The maintainer reviews the draft and publishes it.

Build on GitHub's Ubuntu 24.04 runners with a pinned Rust version. Their glibc 2.39 is older than that of every supported system. Only the last job may write, and it runs no code from the repository.

## Alternatives

- release-plz and release-please open the release pull request and create the tag from CI, with commits the maintainer did not sign. release-plz is also built around publishing to a crate registry.
- Building in the Nix shell links to the Nix store. Patching the binary afterwards adds a step that a plain build does not need.
- Building in a Debian 13 container needs a second image to maintain, and its newer glibc excludes more systems.
- `cargo about` replaces some licence files with a generic text without an error, `cargo bundle-licenses` also lists crates for other systems, and neither covers the standard library. [notices.py](../../.github/notices.py) copies the files as shipped and needs only Rust and Python, which the build runner already has.
- Publishing without a draft saves one click, but a wrong release cannot be taken back once someone has downloaded it.

## Consequences

Subjects of `feat`, `fix` and `perf` commits become release notes, so write them for users. A failed run leaves at most a draft: delete it with its tag, fix the cause and tag again. The attestation proves which workflow and commit built a file, not that the code is safe. The guests with real ZFS still test the source, not the released file.
