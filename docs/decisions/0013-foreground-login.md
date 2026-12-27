# 0013. Sign in only as the invoking account in foreground mode

**Status:** Accepted; what counts as activity is amended by [ADR 0018](0018-visible-panel-activity.md)

## Context

[ADR 0009](0009-oidc-authentication.md) starts with existing Linux accounts via PAM and forbids giving the web process access to password hashes. The [Debian 13 guest](../../tests/vm/README.md#pam-as-an-unprivileged-caller) shows that an unprivileged process can verify only the account it runs as. Other accounts fail even with the correct password. Locked, expired and password-change-required accounts are denied when both `authenticate` and `acct_mgmt` must succeed. The foreground explorer must not install PAM configuration, so it can only use a service that already exists.

## Decision

- Accept exactly one identity in `serve`: the account from the process's real UID, resolved through NSS at startup. Ignore `$USER` and `$LOGNAME`. The submitted user name never selects an account: any other name is refused like a wrong password, after the same PAM check, so the page does not name the account. Refuse to start as root.
- Use the existing `login` PAM service. Its `pam_nologin` check honours a host-wide login block. Every refusal takes two seconds; Zino switches off the random delay of PAM, which would tell one refusal from another. Never fall back to another service or to an unauthenticated mode.
- Grant a session only when `pam_authenticate` and `pam_acct_mgmt` both return `PAM_SUCCESS`. Treat every other result, including a required password change, as a denial. Reject an empty password before calling PAM. Do not open PAM sessions or change credentials.
- Run PAM calls off the async runtime, one at a time. Return the same generic message for every denial. Never log, echo or store the password; zero the buffer after use.
- Keep sessions in memory only, with a random token in an `HttpOnly`, `SameSite=Strict` cookie. Expire after 15 minutes idle and 8 hours total. Logout and process exit end every session.

## Alternatives

`other` behaves identically on Debian but is the fallback for unknown services and skips `pam_nologin`. A dedicated `/etc/pam.d/zino` would be clearer but violates the no-provisioning promise of foreground mode; the installed service uses `login` as well. Verifying arbitrary accounts needs a privileged helper, which only the [installed service](0049-service-account-and-grants.md) has. Skipping the password for the already-running user would let anyone who reaches the loopback port read inventory as that user.

## Consequences

Foreground mode serves one person. Several people sign in through the installed service. Hosts whose `login` stack needs a terminal, PAM modules that prompt for more than a password or a lockout policy such as `pam_faillock` may deny every attempt; report that instead of retrying elsewhere. [ADR 0014](0014-pam-binding.md) decides the PAM binding. Test every scenario of the [access contract](../../openspec/specs/explorer-access/spec.md) in the guest.
