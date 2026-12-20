# Isolated OIDC trial

A test-only experiment for [the archived trial](../../openspec/changes/archive/2026-12-20-explore-oidc-login/proposal.md), whose contract is the [oidc-lab spec](../../openspec/specs/oidc-lab/spec.md). It does not change `serve`, PAM, the demo or any host state, and the [client](../oidc-lab/src/main.rs) is never shipped.

```sh
nix develop .#lab -c bash tests/oidc/run.sh            # all cases, about 1.5 minutes
nix develop .#lab -c bash tests/oidc/run.sh --grep outage
```

[run.sh](run.sh) generates a client secret and three user passwords in a fresh `/tmp/zfsui-oidc.*` directory and fills them into the [realm template](realm.json). It starts Keycloak from the pinned lab shell with [provider.sh](provider.sh), builds the client from its own workspace and lockfile, and runs [Playwright](lab.spec.js) without traces, videos or screenshots. Everything listens on `127.0.0.1` with free ports. On exit, including failure or Ctrl-C, it stops both processes, deletes the directory and fails if anything remains. It also checks the output it prints for the generated credentials and for JWTs.

The realm has one confidential client with PKCE (`S256`) and a `groups` claim in the ID token. `viewer` is in `nas-viewers`. `stranger` has the same email address but no group, and `outsider` is in `nas-other`. Only `nas-viewers` grants the synthetic view; `/api/write` and `/api/journal` always refuse. `/login?fault=…` injects a wrong state, nonce, PKCE verifier, audience, issuer, signature or clock. The local session lasts 45 seconds.

Keycloak's store package is prebuilt and read-only. `provider.sh` therefore gives it a home that links `lib`, `providers` and `themes` and keeps `conf` and the H2 database in the run directory. Startup takes about 30 seconds.
