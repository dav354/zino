set default-list

[doc('Format and lint everything')]
fmt:
    treefmt

[doc('Check formatting, Rust, fixtures and OpenSpec changes')]
check:
    nix flake check
    openspec validate --all --strict --no-interactive
    cargo clippy --locked --workspace --all-targets -- -D warnings
    cargo test --locked --workspace
    bash tests/fixtures/check.sh
