# 0018. Count a visible task panel as session activity

**Status:** Accepted

## Context

[ADR 0013](0013-foreground-login.md) ends a session after 15 minutes without a request and after 8 hours in total. With the [0.2 task panel](../../ROADMAP.md#02--watch-work-happen) an operator may watch a scrub for longer than 15 minutes without clicking. The maintainer found sign-out after 15 minutes too disruptive. An open event stream alone is not evidence that anyone is looking: a forgotten background tab would hold the session for 8 hours.

## Decision

The task panel script sends a keepalive request every 5 minutes while the page is visible, based on the Page Visibility API. A keepalive counts as activity like any other request. An open event stream does not. A hidden tab sends nothing, so its session ends after 15 idle minutes. The 8-hour limit, logout and process exit end every session as before. This replaces ADR 0013's notion of activity; its timeouts stay unchanged.

## Alternatives

Raising the idle timeout to 60 minutes for every page is simpler but keeps a forgotten tab signed in for an hour. Counting the open stream as activity keeps background tabs signed in for 8 hours.

## Consequences

Without JavaScript nothing changes. A visible but unattended screen stays signed in up to 8 hours; operators should lock their screen. Test that a hidden page sends no keepalive and that the stream ends at expiry.
