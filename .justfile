set default-list

[doc('Format and lint everything')]
fmt:
    treefmt

[doc('Check formatting and lints')]
check:
    nix flake check
