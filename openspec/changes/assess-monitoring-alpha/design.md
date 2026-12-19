# Monitoring alpha assessment

## Context

The [vision promises](../../../VISION.md#promises-worth-testing) include independent SSH work and offline operation. The guest proves only the covered versions and workflows. A successful monitoring trial would not establish installer or write safety.

## Goals / Non-Goals

Assess readiness for voluntary read-only feedback. Keep outreach, release approval and publication separate.

## Decisions

- **Reproducible candidate:** on a named revision, check local demo instructions and the Debian guest login, SSH scrub continuity, interrupted streams, journal denial, refusal of writes and clean shutdown. Include CLI, dashboard and display evidence for every claimed feature. Identify skipped platforms and fixture-only failures.
- **Safe feedback:** review a minimal example report with versions, reproduction steps and sanitized symptoms. Request no raw journal, full inventory, access tokens, passwords, SSH keys, private machine identifiers or remote access. No automatic uploads.
- **No-go:** if a claimed behavior lacks evidence, a security or data safety problem remains, or trial instructions are unsafe, document the blocker and retest conditions instead of suggesting publication. A deliberately excluded platform is not a tested one.

## Risks / Trade-offs

Forum readers could mistake monitoring for supported administration. Limit any later invitation to verified read-only workflows and make the lack of release and support guarantees clear.
