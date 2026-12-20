## 1. Security review

- [x] 1.1 Review [ADR 0009](../../../../docs/decisions/0009-oidc-authentication.md), the isolated test boundary, provider and client, callback handling, artifact redaction and cleanup. Obtain explicit approval before adding lab tooling.

## 2. Trial

- [x] 2.1 Provision the local provider and synthetic viewer. Exercise allowed and unmapped logins, request binding, claim validation and denied operations with browser and negative fixture tests.
- [x] 2.2 Test logout, expiry, provider stop and restart. Measure how long a pre-existing session remains valid and verify teardown after failure.
- [x] 2.3 Rerun the foreground access and demo isolation tests. Inspect retained artifacts for credential leakage without printing secrets.

## 3. Decision

- [x] 3.1 Record each result, limitations and open managed-login and recovery decisions in [evidence.md](evidence.md). Run project checks and request review of the trial and ADR 0009 separately.
- [x] 3.2 After merge, archive only the lab contract and update links. Do not change the explorer access baseline.
