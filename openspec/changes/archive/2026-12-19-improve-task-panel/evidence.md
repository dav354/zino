# Task panel evidence

## Checks

- `nix develop -c just fmt`, `nix develop -c just check` and `git diff --check` on x86_64 Linux: 121 Rust tests, fixture checks, Clippy, formatting and 15 strict OpenSpec validations passed. Nix omitted aarch64 Linux.
- `nix develop -c cargo build --locked` followed by `nix develop .#lab -c playwright test --config tests/e2e/playwright.config.js`: 11 Chromium tests passed against the local demo. The first run compared entire rows and failed on whitespace between server-rendered cells. The test now compares the individual cell values in order. The resize, collapsed-update and late-response cases also passed three repeated runs each.
- `nix develop .#lab -c bash tests/vm/capture.sh e2e`: all 16 Chromium tests and all 12 harness steps passed in the [disposable Debian 13 guest](../../../../tests/vm/README.md#browser-scenarios).

## Scenario map

The local tests (`tests/e2e/demo.spec.js`, removed in 8cacb84) use the synthetic demo. Intercepted API responses and injected events are browser fixtures, not observations from Debian. The [router tests](../../../../crates/zino/tests/suite/live.rs) check server-rendered fallback markup; the [demo tests](../../../../crates/zino/tests/suite/web.rs) allow only the three presentation buttons and no forms or inputs.

| Scenario                                 | Evidence                                                                                                                                                                                                                      |
| ---------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Make room for inventory                  | `resize and collapse stay local to the tab across navigation` drags the handle, checks arrow keys, focus and the reported value, then shrinks the viewport to 400 × 360 and restores it.                                      |
| Collapse and restore                     | The same test follows a pool-to-dataset link, reloads, checks the visible stream status and restores the chosen height.                                                                                                       |
| Tab-local layout                         | The same test inspects the two saved fields and checks an independently opened tab after reload.                                                                                                                              |
| Unusable preferences                     | `panel still works with invalid tab storage` and `panel still works with blocked tab storage` exercise invalid values and a simulated browser refusal.                                                                        |
| Check history while inspecting a dataset | `the task panel follows the synthetic scrub on every page` compares all four demo entries cell by cell with the full page and checks the dataset URL.                                                                         |
| No automatic journal reads               | `inline history is on demand and shares the existing task stream` counts requests through view switching, collapse, navigation and reload.                                                                                    |
| Updates while tasks are out of view      | `a task update received while collapsed replaces the previous row` injects a pause into the demo stream. The on-demand test counts one stream during panel interaction. The guest checks a real pause and keepalives (below). |
| History is empty or unavailable          | `history distinguishes empty, denied, failed and signed-out responses` intercepts empty, denied, failed, malformed and HTTP 502 responses, then allows a real demo retry. The guest verifies denial and readable entries.     |
| Session expires before opening History   | The same test injects HTTP 401 and checks the sign-in prompt and absence of old rows. This case is simulated.                                                                                                                 |
| Late history response                    | `late history cannot replace a newer snapshot or inject markup` delays the first response until the second has rendered and checks that markup stays text.                                                                    |
| Demo history                             | `the task panel follows the synthetic scrub on every page` checks the demo marker and advances the clock past a keepalive interval without a request.                                                                         |
| History without scripts                  | `without scripts the panel shows the tasks as of page load` checks the snapshot, hidden controls and working full-page link. `every_page_shows_the_task_panel` checks the fallback in authenticated HTML.                     |

## Guest checks and limits

The [guest browser tests](../../../../tests/e2e/explorer.spec.js) exercised these scenarios with the existing HTTP session and journal permissions:

- `only a visible panel sends keepalives` observed a denied history read, then one keepalive with the panel collapsed on a visible page and none during the next interval with simulated hidden visibility.
- `two clients rediscover the same SSH scrub after SIGTERM` verified the [SSH continuity promise](../../../../VISION.md#promises-worth-testing). After restart, the harness paused the scrub while History was selected. The hidden row changed to paused before returning to Tasks. The same ID appeared once and progress matched the guest.
- `the journal group unlocks history and an active unit is identified` found the ZED scrub event and unit in both the panel and full-page history after the harness changed the guest account's groups and restarted `serve`.

The report showed no storage drift, no changed files in the monitored paths and no password in the server log. Both restarts and shutdown exited 0. The trace counted 571 calls and no outgoing IP destinations after attachment. This does not cover startup before attachment, other browser engines, physical touch input or installer removal.
