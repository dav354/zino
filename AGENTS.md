# Working on zfsui

Use English for repository content, code, issues and commits. Reply to the maintainer in their language. Ask before resolving ambiguous requirements, changing architecture or security boundaries, adding production dependencies, publishing anything or performing irreversible operations.

Before asking about prior decisions, read the relevant documents and any supplied planning conversation in full. Resolve earlier brainstorming against later clarifications. Do not ask the maintainer to repeat settled choices. If a source is incomplete, say which part is missing.

## Keep the plan usable

- Give each rule one home. Link to it instead of restating it: [vision](VISION.md) for purpose and product-level acceptance criteria, [roadmap](ROADMAP.md) for scope, [ADRs](ARCHITECTURE.md#decision-index) for decisions and rationale, [architecture](ARCHITECTURE.md) for mechanisms and OpenSpec scenarios for testable requirements. Keep [workflows](docs/FEATURES.md), [CLI examples](docs/CLI.md) and [UX](docs/UX.md) focused on what the operator does.
- Record every new idea, including deferred work, in `ROADMAP.md`. Give it a milestone, an explicit later slot or an open question. Preserve the rationale when postponing or rejecting it. Keep time and line-count estimates out of the roadmap. Do not silently turn an idea into a requirement.
- Keep durable working agreements here, not just in chat. Treat the documented plan as the baseline. Continue through approved tasks without routine checkpoints. Stop and ask when a requirement is uncertain, an ADR needs a decision or an explicit approval above is required. Keep the README focused on the v1.0 experience and operator choices, with a prominent GitHub `[!WARNING]` distinguishing the preview from what runs today. Update it when actual commands or shipped behavior change. Keep post-1.0 ideas separate.
- For a consequential choice, write `docs/decisions/NNNN-short-name.md` with status, context, decision, alternatives and consequences. Link it from the architecture index. Supersede rather than rewrite accepted decisions. A proposed ADR is not permission to implement it. For suggestions to switch to Cockpit, check [ADR 0011](docs/decisions/0011-standalone-over-cockpit.md) before reopening the decision.
- Use GitHub for future issues, milestones, reviews and Actions. Only break down the current milestone, possibly the next. Link issues to specs instead of copying requirements. Do not create remote resources or push unless asked.

## Plan before implementing

1. For a feature, propose one change under `openspec/changes/<verb-name>/`: why, scope, design where needed, tasks and testable deltas in `specs/<capability>/spec.md`. `openspec/specs/` is for the implemented baseline, never a wishlist.
2. Review scope and unresolved questions with the maintainer. Only implement approved work. A roadmap entry alone is not approval. A small bug fix can use an issue and regression test instead.
3. Test each scenario and check the applicable [Promises worth testing](VISION.md#promises-worth-testing). Record evidence, update the docs, then request review. After merge, archive the change, reconcile baseline specs and update links to point to the new baseline. Never mark untested work done.

## Before touching host integration

- Check the [ownership boundaries](ARCHITECTURE.md#who-owns-what), [write path](ARCHITECTURE.md#write-path-future-work-absent-in-01) and [privilege separation decision](docs/decisions/0004-privilege-separation.md) before changing an adapter. Never interpolate shell commands or bypass authorization, read-only checks or destructive-action confirmation.
- Never expose secrets in output, logs, history, fixtures or documents. Run storage tests only against fixtures or disposable VMs, never host disks or a production NAS.
- Follow the [technology choices](ARCHITECTURE.md#technology-choices) and [integration boundaries](docs/INTEGRATIONS.md). Justify new dependencies and require an ADR for production runtime dependencies.

## Verify before committing

Use `nix develop` or the reviewed `.envrc`. Mark new paths with `git add -N <path>` so flake checks see them. Run `just fmt`, `just check` and `git diff --check`. Inspect the staged diff and run `git diff --cached --check`. Report failures and skipped checks; do not hide them by disabling signing, tests or linters.

Once application code exists, add focused unit and fixture tests. Every storage write needs Debian VM integration tests, including failure paths. Exercise browser changes with Playwright, and prove native services survive removal before release. The lab shell provides tools, not a preconfigured guest.

## Commits, changelog and SemVer

- When asked to commit, split by intent into independently checkable, signed Conventional Commits. Stage only the intended paths. Respect configured signing; if the hardware key is unavailable, stop and ask. Do not push, tag or release implicitly.
- Write a lowercase English `type(scope): summary` without a trailing period. Include a body after a blank line explaining why and what changes for the user or developer. Write the subject so it can stand alone in a changelog. Reference relevant GitHub issues when applicable.
- For work co-authored by Pi, end the message with a trailer after a blank line naming the model that did the work. Read the current model from `PI_MODEL`; it can change during a session, so check before every commit and credit each commit to the model that wrote its changes. If several models contributed, add one trailer each. Ask if unclear. Examples:

```text
Co-authored-by: Pi (Claude Opus 5.5) <pi@example.invalid>
Co-authored-by: Pi (GPT-6.3 Astra) <pi@example.invalid>
```

- Group release notes by scope and user-visible impact since the previous tag. `fix` → patch, `feat` → minor. Mark incompatible changes with `!` and a `BREAKING CHANGE:` footer explaining migration. Breaking changes bump minor during `0.x` and major from `1.0` onward. The highest applicable bump wins.
- `docs`, `chore`, `test`, `ci`, `style` and internal `refactor` changes alone do not trigger a product release. Do not label planned features as shipped. The first release and promotion to `1.0` require explicit approval.
