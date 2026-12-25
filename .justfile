set default-list

[doc('Format and lint everything')]
fmt:
    treefmt

[doc('Check formatting, Rust, fixtures, OpenSpec changes, dependency rules and vendored files')]
check:
    nix flake check
    openspec validate --all --strict --no-interactive
    cargo clippy --locked --workspace --all-targets -- -D warnings
    cargo test --locked --workspace
    cargo check --locked --manifest-path fuzz/Cargo.toml
    python3 tests/fixtures/check.py
    cargo deny --locked check bans licenses sources
    just notices >/dev/null
    cd crates/web/static/vendor && sha256sum --check --quiet SHA256SUMS

[doc('Print the licence texts of what the binary contains')]
notices:
    @python3 .github/notices.py

[doc('Check dependencies for known vulnerabilities; downloads the RustSec database')]
audit:
    cargo deny --locked check advisories

[doc('Line coverage of the workspace tests')]
cov:
    cargo llvm-cov --locked --workspace --summary-only

[doc('Mutation testing of plan and helper checks; pass extra cargo-mutants options')]
mutants *args:
    RUSTFLAGS='-Clink-arg=-fuse-ld=mold' CARGO_PROFILE_DEV_DEBUG=0 cargo mutants --test-tool nextest --package zino-core --package zino-helper --test-workspace true --file 'crates/core/src/change/**' --file 'crates/helper/src/**' {{ args }}

[doc('Fuzz the helper protocol and the native output parsers, each target for this many seconds')]
fuzz seconds='60':
    python3 fuzz/seeds.py
    for target in $(cargo fuzz list); do cargo fuzz run --sanitizer none $target -- -max_total_time={{ seconds }} -timeout=5 || exit 1; done

[doc('Browser tests on an invented NAS; pass extra Playwright options; needs the lab shell')]
browser *args:
    cargo build --locked --example nas
    playwright test --config tests/e2e/playwright.config.js {{ args }}

[doc('Browser tests in Firefox, without comparing images; needs the lab shell')]
firefox: (browser "--project=firefox")

[doc('Set the next version and write its changelog, to review and commit; the first version must be named')]
release version='':
    #!/usr/bin/env bash
    set -euo pipefail
    git diff --quiet HEAD || { echo "Commit or stash your changes first." >&2; exit 1; }
    version='{{ version }}'
    if [[ -z $version ]]; then
        last=$(git describe --tags --abbrev=0 --match 'v*' 2>/dev/null) || { echo "Name the first version: just release VERSION" >&2; exit 1; }
        next=$(git cliff --bumped-version)
        [[ $next != "$last" ]] || { echo "Nothing since $last needs a release." >&2; exit 1; }
        version=${next#v}
    fi
    sed -i "/^\[workspace.package\]/,/^\[/s/^version = .*/version = \"$version\"/" Cargo.toml
    cargo update --workspace --offline
    cargo update --workspace --offline --manifest-path fuzz/Cargo.toml
    git cliff --unreleased --tag "v$version" --prepend CHANGELOG.md
    treefmt CHANGELOG.md
    echo "Review CHANGELOG.md, then commit: chore(release): prepare $version"
