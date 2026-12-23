# Tests

- [vm](vm/README.md) boots disposable Debian guests with real OpenZFS: native probes and Zino end to end.
- [e2e](e2e/) holds the Playwright tests. [workspace](e2e/workspace/) runs without a guest, each other file drives the guest scenario of the same name.
- [checks](checks/) decides whether a guest report is as expected, for live runs and saved fixtures.
- [fixtures](fixtures/) keeps recorded output of real systems. `tests/fixtures/check.py` checks it without a guest.
- [oidc](oidc/README.md) tries login through an identity provider with the client in [oidc/client](oidc/client/), which is never shipped.

Rust tests live next to the [crates](../crates/). Those of the whole program share one binary, [suite](../crates/zino/tests/suite/main.rs); `cargo test -p zino --test suite helper::` runs one subject.

## Browser tests without a guest

```sh
nix develop .#lab -c cargo build --locked --example nas
nix develop .#lab -c playwright test --config tests/e2e/playwright.config.js
```

Playwright starts the [invented NAS](../crates/zino/examples/nas.rs), signs in once and runs the [workspace tests](e2e/workspace/). `just firefox` runs the same tests in Firefox from the lab shell, without comparing images. To look around yourself, run `target/debug/examples/nas 8080` and sign in with `correct`.
