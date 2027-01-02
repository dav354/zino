# Sign-in through an identity provider

```sh
nix develop .#lab -c bash tests/oidc/service/run.sh keycloak    # about 1.5 minutes each
nix develop .#lab -c bash tests/oidc/service/run.sh authelia --grep outage
```

[run.sh](service/run.sh) starts the provider from the pinned lab shell and the service of Zino over the [invented NAS](../../crates/zino/examples/nas.rs), then signs in with [Playwright](service/service.spec.js). Everything listens on `127.0.0.1` with free ports. Every credential is made for the run in a fresh `/tmp/zino-oidc.*` directory, which goes away on exit, and the output is checked for them and for tokens. There are no traces, videos or screenshots.

- `chief` is in `nas-admins`, `viewer` in `nas-viewers` and `outsider` in `nas-other`. `stranger` has the e-mail address of `viewer` but no group.
- The service only speaks HTTPS, so [proxy.js](service/proxy.js) stands in front of the provider with a certificate of the run. It can also alter a token: it signs a wrong audience, issuer or time with a key that it adds to those of the provider, or damages the signature. Signed the same way without a fault, a token is accepted. State, nonce and PKCE are altered on the way to the provider.
- Zino is at `localhost` and the provider at `127.0.0.1`, so for the browser they are different sites.
- [keycloak.sh](service/keycloak.sh) and [authelia.sh](service/authelia.sh) hold working settings of both. Keycloak refuses a sign-in that asks for the scope `groups`, while Authelia needs it.

The guest scenario [`e2e-provider`](../vm/README.md#browser-scenarios) covers the packaged units, and the Rust tests in [oidc.rs](../../crates/zino/tests/suite/oidc.rs) what a provider can get wrong.
