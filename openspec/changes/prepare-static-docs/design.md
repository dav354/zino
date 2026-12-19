# Static guide build

## Context

The [README](../../../README.md#try-the-preview) covers the working commands. The [CLI](../../../docs/CLI.md) and [integration examples](../../../docs/INTEGRATIONS.md) mix preview and future interfaces.

## Goals / Non-Goals

Give operators one trustworthy starting point. Keep source documentation authoritative, avoid another UI implementation and do not deploy anything.

## Decisions

- Review the smallest Markdown-to-static build that preserves warnings, local links and code blocks against the [suggested documentation stack](../../../ARCHITECTURE.md#technology-choices). Choose tooling before adding build dependencies. Keep it outside the product build.
- Render an explicit set of pages and assets. Check project-subpath links using a local static server. Link to evidence rather than copying reports, guest captures or generated test output. Do not fetch analytics, fonts or scripts from third parties.
- Verify example commands against the reviewed binary, not against other proposed changes. Document how to run `zfsui demo` locally or in a VM. Do not embed a demo or connect to a visitor's loopback address.

## Risks / Trade-offs

Preview commands can drift as sibling changes land. Rebuild and check the guide at the selected revision. Hosting, a remote and publication permission are separate from local readiness.
