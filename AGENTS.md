# Working on Zino

Use English for repository content, code, issues and commits. Reply to the maintainer in their language. Ask before resolving ambiguous requirements, changing architecture or security boundaries, adding production dependencies, publishing anything or performing irreversible operations.

Before asking about prior decisions, read the relevant documents and any supplied planning conversation in full. Resolve earlier brainstorming against later clarifications. Do not ask the maintainer to repeat settled choices. If a source is incomplete, say which part is missing.

## Keep the plan usable

- Give each rule one home. Link to it instead of restating it: [vision](VISION.md) for purpose and product-level acceptance criteria, [roadmap](ROADMAP.md) for scope, [ADRs](ARCHITECTURE.md#decision-index) for decisions and rationale, [architecture](ARCHITECTURE.md) for mechanisms and OpenSpec scenarios for testable requirements. The [CLI guide](docs/CLI.md) and the [API](docs/API.md) describe only what works, [planned behavior](docs/FEATURES.md) and [UX](docs/UX.md) hold details of planned features beyond their roadmap entry.
- Record every new idea, including deferred work, in `ROADMAP.md`. Give it a milestone, an explicit later slot or an open question. Preserve the rationale when postponing or rejecting it. Keep time and line-count estimates out of the roadmap. Do not silently turn an idea into a requirement.
- Keep durable working agreements here, not just in chat. Treat the documented plan as the baseline. Continue through approved tasks without routine checkpoints. Stop and ask when a requirement is uncertain, an ADR needs a decision or an explicit approval above is required. At each finished, checked task, propose its commits and wait for approval before committing. Until 0.5, keep the README's v1.0 preview and its prominent GitHub `[!WARNING]`, correct only what becomes wrong and do not extend it. As part of 0.5, rewrite it to show only what works, and leave plans to `ROADMAP.md`.
- Write less. Describe work beyond the next milestone only in `ROADMAP.md`, in a few sentences. Shorten or delete text that a spec, test or the code already covers instead of updating it in several places.
- For a consequential choice, write `docs/decisions/NNNN-short-name.md` with status, context, decision, alternatives and consequences. Link it from the architecture index. Update accepted decisions in place; Git holds the history. If one is merged into another, the index says where its number went. A proposed ADR is not permission to implement it. For suggestions to switch to Cockpit, check [ADR 0011](docs/decisions/0011-standalone-over-cockpit.md) before reopening the decision.
- Use GitHub for future issues, milestones, reviews and Actions. Only break down the current milestone, possibly the next. Link issues to specs instead of copying requirements. Do not create remote resources or push unless asked.

## Plan before implementing

1. For a feature, propose one change under `openspec/changes/<verb-name>/`: why, scope, design where needed, tasks and testable deltas in `specs/<capability>/spec.md`. `openspec/specs/` is for the implemented baseline, never a wishlist.
2. Review scope and unresolved questions with the maintainer. Only implement approved work. A roadmap entry alone is not approval. A small bug fix can use an issue and regression test instead.
3. Test each scenario and check the applicable [Promises worth testing](VISION.md#promises-worth-testing). Record evidence in the change's `evidence.md`, mapping each scenario to guest, fixture or browser tests and naming fixture-only cases. Update the docs, then request review. After merge, archive the change, reconcile the baseline specs and point links there. Then delete the archived folder unless something links to it; move a measured fact that code or a decision relies on to the ADR, spec or [guest lab](tests/vm/README.md) first. Never mark untested work done.
4. Merge through a pull request on GitHub with a merge commit, one per feature or per section of a larger change. The maintainer merges after review and green checks. Push a branch and open its pull request only when asked. Start the next change on a branch from `main`.

## Before touching host integration

- Check the [ownership boundaries](ARCHITECTURE.md#who-owns-what), [write path](ARCHITECTURE.md#write-path) and [privilege separation decision](docs/decisions/0004-privilege-separation.md) before changing an adapter. Never interpolate shell commands or bypass authorization, read-only checks or destructive-action confirmation.
- Never expose secrets in output, logs, history, fixtures or documents. Run storage tests only against fixtures or disposable VMs, never host disks or a production NAS.
- Import functions and types at the top of a module. Call system functions by their full path, such as `rustix::fs::openat2` or `libc::getsockopt`, so that they stand out, and use full paths where names collide.
- Follow the [technology choices](ARCHITECTURE.md#technology-choices) and [integration boundaries](docs/FEATURES.md#integrations). Justify new dependencies and require an ADR for production runtime dependencies.

## Verify before committing

Use `nix develop` or the reviewed `.envrc`. Mark new paths with `git add -N <path>` so flake checks and the guest seed see them. Run `just fmt`, `just check` and `git diff --check`. Inspect the staged diff and run `git diff --cached --check`. Report failures and skipped checks; do not hide them by disabling signing, tests or linters.

The maintainer may edit files while you work. Stage only your own hunks. If a file mixes both, stage a copy without the foreign change via `git hash-object -w` and `git update-index --cacheinfo`, and mention it.

Add focused unit and fixture tests. Every storage write needs Debian VM integration tests, including failure paths. Exercise browser changes with Playwright, and prove native services survive removal before release. The lab shell provides tools, not a preconfigured guest.

## Lab and tooling pitfalls

- The first guest run builds a cached image, later runs start from it. Start `tests/vm/capture.py` in the background with stdout, stderr and the exit code written to files in a `mktemp -d` directory, then poll the exit file. Review the report before trusting fixtures.
- Build, check and run guests on the workstation, one guest run at a time. The maintainer's Proxmox test host is for what needs an installed Proxmox VE. Start long jobs as systemd units: they outlive the session, and a shell's `&` makes children ignore SIGINT, which breaks the test that interrupts the helper.
- `capture.py` seeds the guest from `git ls-files`. An untracked new file is missing in the guest build.
- Never use `pkill -f` with a pattern that also matches your own command line; it kills the calling shell. Find guests with `ps -eo pid,args | grep '[q]emu-system'`.
- Prettier (`just fmt`) breaks Askama tags placed inside an HTML attribute list. Put tags only in attribute values or around whole elements, and render states as values, e.g. `aria-current="{{ item.current }}"`.
- The stylesheet in `base.html` contains attribute selectors. Assert on attributes in context (`" aria-current="page"`), not on the bare string.
- Prettier realigns Markdown tables. Change cell contents, then run `just fmt` again instead of matching whole padded rows.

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
- Prepare a release with `just release` on a branch and follow [ADR 0046](docs/decisions/0046-release-process.md). Edit the new changelog section for users before committing it.
