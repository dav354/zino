# Tests

`just --list test` names every suite.

- [vm](vm/README.md) boots disposable Debian, Ubuntu and Proxmox VE guests with real OpenZFS: native probes and Zino end to end.
- [e2e](e2e/) holds the Playwright tests. [workspace](e2e/workspace/) runs without a guest, each other file drives the guest scenario of the same name.
- [checks](checks/) decides whether a guest report is as expected, for live runs and saved fixtures.
- [fixtures](fixtures/) keeps recorded output of real systems. `tests/fixtures/check.py` checks it without a guest.
- [oidc](oidc/README.md) tries login through an identity provider with the client in [oidc/client](oidc/client/), which is never shipped.

Rust tests live next to the [crates](../crates/). Those of the whole program share one binary, [suite](../crates/zino/tests/suite/main.rs); `cargo test -p zino --test suite helper::` runs one subject.

## Browser tests without a guest

```sh
just test::browser
```

Playwright starts the [invented NAS](../crates/zino/examples/nas.rs), signs in once and runs the [workspace tests](e2e/workspace/). `just test::firefox` runs the same tests in Firefox, without comparing images. CI compares the images too and keeps the differences as the artifact `browser`. After an intended change, renew them with `just test::browser looks --update-snapshots` and review them before committing. To look around yourself, run `target/debug/examples/nas 8080` and sign in with `correct`.

## Fuzzing

`just test::fuzz 600` runs every [target](../fuzz/fuzz_targets/) for ten minutes. [seeds.py](../fuzz/seeds.py) fills the corpora from the fixtures and from example requests. After a failure, `cargo fuzz run --sanitizer none <target> <file>` repeats the input that libFuzzer saved in `fuzz/artifacts/`; fix it together with a regression test in the crate. The targets run without a sanitizer: Nixpkgs builds its compiler without one, and the parsers contain no `unsafe`.
