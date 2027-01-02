# 0059. Guide the setup with documentation and a list

**Status:** Accepted; used by [Guide the setup](../../openspec/changes/guide-the-setup/proposal.md)

## Context

After the installation, an operator has to learn which options exist and what the server still lacks. The options stand in two short files that are written once.

## Decision

- The online documentation explains the setup, with an example for each option. `/etc/default/zino` carries short comments.
- The first visit in the browser derives its list from the state of the host and changes nothing; each entry leads to the form that exists for it.
- The configurator comes later, with the website. It is a static page that prints files and commands, sends nothing, and puts a placeholder where a secret belongs. It needs its own approval before it is published.

## Alternatives

- **`zino setup` in the terminal** would be a second way as root to write files that an editor changes as well, with its own previews and handling of an interruption. Reconsider it if testers fail with the guide.
- **A setup in the browser** would need the right to write grants, which would let the web process extend its own rights ([ADR 0049](0049-service-account-and-grants.md)).
- **One JSON Schema** for server, setup and configurator has no second consumer before the configurator. `schemars` would derive it from Rust types, but adds a dependency for one file.
- **debconf** asks during the installation, before anybody has seen Zino, and only on Debian.

## Consequences

A new option needs its place in the guide by hand. The configurator has to bring a way to stay in step with each release.
