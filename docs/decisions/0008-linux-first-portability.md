# 0008. Use Linux first and expose capabilities

**Status:** Accepted

## Context

Debian is the initial host. OpenZFS versions, service names, security policy and sharing mechanisms differ even between Linux distributions. FreeBSD and illumos differ more substantially.

## Decision

Use Debian 13 as the reference and integrate systemd, journald and native credentials directly in the Linux adapter. Keep domain models and UI free of platform commands. Separate storage, sharing and platform integration where behavior actually differs. Expose detected capabilities to clients and enforce them server-side.

## Alternatives

Scattered distribution-name tests miss custom installations. A universal abstraction before the second backend adds speculative work and can weaken native integration. Permanent Debian-only coupling would unnecessarily constrain storage-only ports.

## Consequences

Support is earned per tested feature and platform. Trial Ubuntu before broader Linux coverage. Leave FreeBSD and illumos open without gating 1.0. On declarative hosts distinguish generated settings from mutable runtime state instead of overwriting generated files.
