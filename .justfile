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
    python3 tests/fixtures/check.py

[doc('Check dependencies for known vulnerabilities; downloads the RustSec database')]
audit:
    cargo audit

[doc('Line coverage of the workspace tests')]
cov:
    cargo llvm-cov --locked --workspace --summary-only

[doc('Mutation testing of plan and helper checks; pass extra cargo-mutants options')]
mutants *args:
    RUSTFLAGS='-Clink-arg=-fuse-ld=mold' CARGO_PROFILE_DEV_DEBUG=0 cargo mutants --test-tool nextest --package zino-core --package zino-helper --test-workspace true --file 'crates/core/src/change/**' --file 'crates/helper/src/**' {{ args }}
