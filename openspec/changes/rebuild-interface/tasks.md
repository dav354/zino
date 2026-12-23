## 1. Review

- [x] 1.1 Review the scope and [ADR 0034](../../../docs/decisions/0034-interface-foundation.md) with the maintainer.
- [x] 1.2 Extend the demo data and simulate actions without host access.

## 2. Vertical slice

- [x] 2.1 Move styles into embedded files with tokens and components; remove `unsafe-inline` for styles.
- [x] 2.2 Embed HTMX, restrict it through its configuration and the CSP, and handle expired sessions.
- [x] 2.3 Rebuild the dataset page with tree, tabs, toolbar and one complete dialog.
- [x] 2.4 Review screenshots with the maintainer. The result is the [mockup](mockup.html) and the direction in the [design](design.md).

## 3. Workspace after the review

- [ ] 3.1 Apply the new look: one density, neutral controls, settings page, folding task bar, sortable tables and context menu.
- [ ] 3.2 Keep metric history and rebuild the dashboard with problems, pools, load charts and the largest datasets.
- [ ] 3.3 Rebuild the forms: units, value lists, one dialog per property, several changes in one review. Merge the dataset tabs.
- [ ] 3.4 Rebuild the pool page with device symbols and activity.
- [ ] 3.5 Show zfsui operations and journal entries in the task list.
- [ ] 3.6 Move the browser tests off the demo and remove the command.

## 4. Acceptance

- [ ] 4.1 Test every workflow in Playwright with and without scripts, by keyboard, at 200% zoom and on a narrow screen. Add automated accessibility checks and screenshot comparisons.
- [ ] 4.2 Run the Debian guest end-to-end, map every scenario to evidence, update the documentation and request review.
- [ ] 4.3 After merge, archive the change, reconcile baseline specs and update links.
