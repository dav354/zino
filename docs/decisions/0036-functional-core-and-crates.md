# 0036. Keep a functional core and let crates enforce the boundaries

**Status:** Accepted, implementation pending

## Context

zfsui already separates most rules from side effects: plans, validators and parsers are plain functions, and a helper process applies the result. Nothing enforces that. Modules depend on each other in circles (`change` and `dataset`, `host` and `zpool`, `view` and `web`, `messages` and `workflow`), and the code that runs as root could import HTTP or HTML code without anyone noticing. Shares and schedules will add more of both sides.

## Decision

Build a modular monolith with a functional core and an imperative shell. Every write follows plan, review, apply through the [helper](0004-privilege-separation.md). Split the code into internal crates that still link into [one binary](0001-rust-single-binary.md):

| Crate    | Contents                                                        | May depend on              |
| -------- | --------------------------------------------------------------- | -------------------------- |
| `core`   | Types, rules, parsers and plans; no processes, files or sockets | nothing internal           |
| `system` | OpenZFS commands, `/proc`, journald                             | `core`                     |
| `helper` | Grants, checks and native writes as root                        | `core`, `system`           |
| `web`    | HTTP, templates, sessions and the plan workflow                 | `core`, `system`, `helper` |
| `zfsui`  | `main` and the CLI                                              | all                        |

`web` uses only the client half of `helper`. Inside a crate, group files by subject such as `dataset` and `maintenance`, later `share` and `schedule`, not by technical layer.

Remove the circular dependencies first, as separate behavior-preserving commits. Split the crates after the dataset lifecycle acceptance and before the 0.4 interface.

## Alternatives

- Modules with a written rule cost less but rely on review to notice a wrong import.
- Hexagonal or clean architecture with a trait per dependency adds indirection. Keep traits where tests or a second implementation need them, such as `Runner`.
- Separate services or CQRS solve scaling problems that one NAS does not have.

## Consequences

A wrong dependency fails to compile. The split moves many files, so finish or merge open branches first. Internal crates stay unpublished and share one version.
