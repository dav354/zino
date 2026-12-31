# 0059. Share one schema between server, setup and configurator

**Status:** Accepted; used by [Guide the setup](../../openspec/changes/guide-the-setup/proposal.md)

## Context

Three places will write the same options: the operator by hand, a guided setup and a page that prints a configuration. If each knows the format by itself, they drift apart.

## Decision

- The options of `/etc/default/zino` and the keys of `config.toml` are described once, in the core: name, type, default, explanation, since when. The parser, the help text, the settings page and a JSON Schema come from it. A test compares the schema in the repository with the code.
- `zino setup` runs on the host in a terminal, as root, and asks step by step. It shows the difference of each file before it writes, keeps lines it does not know, and enables nothing by itself. It is no operation of the helper, so no web process can reach it.
- The configurator is a static page on GitHub Pages that reads the schema. It prints files and commands, sends nothing, and puts a placeholder where a secret belongs. A link holds only names of public presets.
- The first visit in the browser derives its list from the state of the host and changes nothing; each entry leads to the form that exists for it.

## Alternatives

- **A setup in the browser** would need the right to write grants, which would let the web process extend its own rights ([ADR 0049](0049-service-account-and-grants.md)).
- **`schemars`** derives the schema from Rust types, but adds a dependency for one file, and explanations and versions would still stand elsewhere.
- **debconf** asks during the installation, before anybody has seen Zino, and only on Debian.

## Consequences

A new option needs an entry in the description, or it does not compile. The configurator is public and needs its own approval before it is published.
