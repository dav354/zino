## 1. Review

- [x] 1.1 Review the command forms, exit codes and open questions with the maintainer.

## 2. Implementation and acceptance

- [x] 2.1 Extract preview building from the web handlers into shared functions; keep the browser output and router tests unchanged.
- [x] 2.2 Add `zfsui plan` with argument validation, terminal rendering and exit codes.
- [x] 2.3 Compare terminal and browser previews for the same fixture states, including every refusal.
- [x] 2.4 Run the previews as `alice` and root in the Debian guest next to the browser and check that storage stays unchanged.
- [x] 2.5 Map every scenario to evidence, update the [CLI guide](../../../../docs/CLI.md) and request review.
- [x] 2.6 After merge, archive the change, reconcile baseline specs and update links.
