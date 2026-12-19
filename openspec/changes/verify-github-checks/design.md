# CI trust boundaries

## Context

The current push and pull request workflow runs Rust and fixture checks with read-only repository access. [The lab](../../../tests/vm/README.md) boots an amd64 image with KVM and seeds the guest from tracked files.

## Goals / Non-Goals

Keep ordinary pull requests fast and independent of KVM. Establish evidence on the actual workflow and runner, not just local YAML validation.

## Decisions

- Keep ordinary smoke checks on fresh GitHub-hosted runners, with read-only contents, pinned actions and no persisted checkout credentials. No deployment permissions or repository secrets.
- Review a separate guest job restricted to an approved revision on a protected branch. Enforce trust outside contributor-editable workflow code at runner assignment, not only with a job condition. Use an ephemeral isolated x86_64 runner with KVM, no host storage passthrough, no ambient credentials and no reusable workspace. Never execute arbitrary PR refs or artifacts in that job.
- Run a bounded [guest smoke](../../../tests/vm/README.md#the-explorer-end-to-end). Keep only sanitized step summaries. A timeout, missing KVM or missing guest report is not a pass.

## Risks / Trade-offs

Hardware availability and live Debian package mirrors can block a run independently of Rust checks. If the runner cannot enforce isolation, keep guest checks local and explicitly blocked in CI.
