set default-list

[doc('Format and lint everything')]
fmt:
    treefmt

[doc('Check formatting, lints and OpenSpec changes')]
check:
    nix flake check
    openspec validate --all --strict --no-interactive
