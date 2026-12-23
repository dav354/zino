## 1. Review

- [x] 1.1 Review the scope and [ADR 0034](../../../docs/decisions/0034-interface-foundation.md) with the maintainer.
- [x] 1.2 Extend the demo data and simulate actions without host access.

## 2. Vertical slice

- [x] 2.1 Move styles into embedded files with tokens and components; remove `unsafe-inline` for styles.
- [x] 2.2 Embed HTMX, restrict it through its configuration and the CSP, and handle expired sessions.
- [x] 2.3 Rebuild the dataset page with tree, tabs, toolbar and one complete dialog.
- [ ] 2.4 Review screenshots in light, dark, compact and comfortable with the maintainer before continuing.

## 3. Complete the workspace

- [ ] 3.1 Convert all dataset actions, the pool page, dashboard, history and sign-in.
- [ ] 3.2 Add sorting, filtering, Standard and Advanced, and small metric charts.
- [ ] 3.3 Show zfsui operations in the task panel.

## 4. Acceptance

- [ ] 4.1 Test every workflow in Playwright with and without scripts, by keyboard, at 200% zoom and on a narrow screen. Add automated accessibility checks and screenshot comparisons.
- [ ] 4.2 Run the Debian guest end-to-end, map every scenario to evidence, update the documentation and request review.
- [ ] 4.3 After merge, archive the change, reconcile baseline specs and update links.
