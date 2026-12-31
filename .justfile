set default-list
set script-interpreter := ['bash', '-euo', 'pipefail']

[doc('Test suites')]
mod test 'just/test.just'

[doc('Lasting test machine to try Zino by hand')]
mod vm 'just/vm.just'

[doc('Format and lint everything')]
[group('develop')]
fmt:
    treefmt

[doc('Check formatting, Rust, fixtures, OpenSpec changes, dependency rules and vendored files')]
[group('develop')]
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
[group('release')]
@notices:
    python3 .github/notices.py

[doc('Check dependencies for known vulnerabilities; downloads the RustSec database')]
[group('release')]
audit:
    cargo deny --locked check advisories

[arg('version', help='only the first version must be named')]
[doc('Set the next version and write its changelog, to review and commit')]
[group('release')]
[script]
release version='':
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
