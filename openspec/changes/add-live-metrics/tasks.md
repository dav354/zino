## 1. Confirm the inputs

- [ ] 1.1 Review scope and the [integration boundaries](../../../ARCHITECTURE.md#who-owns-what). Add an unprivileged guest probe for idle and controlled CPU, disk and network activity. Review and sanitize paired captures.
- [ ] 1.2 Verify source permissions, units and identity rules. Review the proposed fields, limits and cadence in [design](design.md) with the maintainer before implementing the API.

## 2. Readers and delivery

- [ ] 2.1 Add bounded readers with paired fixture tests for exact units, partial failures, counter resets, hotplug and valid zero. Run no host probes in unit tests.
- [ ] 2.2 Implement shared sampling and latest-only delivery. With fake time and readers test subscribe, lag, idle restart, concurrent pages, session loss, task replay independence and isolated demo responses.
- [ ] 2.3 Render dashboard values, errors and disconnects. Exercise demo, no-script, partial failure, reconnect and navigation with Playwright.

## 3. Acceptance

- [ ] 3.1 Compare native guest readings with two authenticated dashboards under load. Confirm only dashboard subscriptions trigger collection, no outbound monitoring traffic and no storage changes by zfsui.
- [ ] 3.2 Run project checks. Record both scenario maps, observed collection cost and unverified cases in `evidence.md`. Update preview and API docs and request review.
- [ ] 3.3 After merge, archive and reconcile specs and links.
