# Test delegated login in an isolated lab

**Status: trial run for [0.2](../../../../ROADMAP.md#02--watch-work-happen), reviewed and archived. No production login change.** See the [evidence](evidence.md).

## Why

Before adding write roles, establish how delegated identity, mapping, expiry and provider failure behave. The existing [foreground login](../../../../docs/decisions/0013-foreground-login.md) authorizes only the invoking Linux account.

## What Changes

- Exercise a local test provider and a test-only client against synthetic resources. Record allow and deny outcomes, including an unavailable provider, before reviewing [ADR 0009](../../../../docs/decisions/0009-oidc-authentication.md).
- Do not change `serve`, PAM, cookies, demo, host access or configuration. No real identities, public callback, write roles, token API or recovery mechanism.

## Capabilities

### New Capabilities

- `oidc-lab`: [Reproducible test-only identity checks](specs/oidc-lab/spec.md), not a supported authentication mode.

### Modified Capabilities

None.

## Impact

Isolated lab assets and tests only. Provider and client selection require review. Any production integration needs a separate change and dependency decision. See [design](design.md) and [tasks](tasks.md).
