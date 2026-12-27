// Live task panel. The server-rendered rows stay correct without this script.
"use strict";

(() => {
  const panel = document.querySelector("[data-tasks]");
  if (!panel) return;
  const content = panel.querySelector("#panel-body");
  const toggle = panel.querySelector("#panel-toggle");
  const handle = panel.querySelector("#panel-resize");
  const key = "zino.panel";
  const failed = panel.querySelector("#panel-failed");
  let height = 160;
  // Without room for panes the page comes first, until someone opens the panel.
  content.hidden = matchMedia(
    "(max-width: 48rem), (max-height: 30rem)",
  ).matches;
  // The failed tasks that were on the screen in this tab.
  let seen = [];

  try {
    const saved = JSON.parse(sessionStorage.getItem(key));
    if (
      Number.isSafeInteger(saved?.height) &&
      saved.height > 0 &&
      typeof saved.collapsed === "boolean"
    ) {
      height = saved.height;
      content.hidden = saved.collapsed;
      if (Array.isArray(saved.seen)) seen = saved.seen;
    }
  } catch {
    // Invalid or unavailable tab storage must not disable live updates.
    console.warn("Cannot restore task panel layout.");
  }
  const save = () => {
    try {
      sessionStorage.setItem(
        key,
        JSON.stringify({
          height,
          collapsed: content.hidden,
          seen: seen.length ? seen : undefined,
        }),
      );
    } catch {
      console.warn("Cannot save task panel layout in this tab.");
    }
  };
  // A failure stays on the folded bar until the panel was open.
  const tellFailures = () => {
    const rows = [...panel.querySelectorAll('tr[data-state="failed"]')];
    const ids = rows.map((row) => row.dataset.task);
    if (!content.hidden && ids.some((id) => !seen.includes(id))) {
      seen = ids;
      save();
    }
    const news = ids.filter((id) => !seen.includes(id)).length;
    failed.textContent = news ? `${news} failed` : "";
  };
  const layout = (requested = height) => {
    const max = Math.floor(parseFloat(getComputedStyle(panel).maxHeight));
    const min = Math.min(100, max);
    const current = Math.max(min, Math.min(Math.round(requested), max));
    panel.style.height = content.hidden ? "auto" : `${current}px`;
    handle.hidden = content.hidden;
    handle.setAttribute("aria-valuemin", min);
    handle.setAttribute("aria-valuemax", max);
    handle.setAttribute("aria-valuenow", current);
    handle.setAttribute("aria-valuetext", `${current} pixels`);
    toggle.setAttribute("aria-expanded", !content.hidden);
    return current;
  };
  let start;
  handle.addEventListener("pointerdown", (event) => {
    if (!event.isPrimary || event.button !== 0) return;
    handle.setPointerCapture(event.pointerId);
    start = panel.offsetHeight + event.clientY;
  });
  handle.addEventListener("pointermove", (event) => {
    if (handle.hasPointerCapture(event.pointerId)) {
      height = layout(start - event.clientY);
    }
  });
  handle.addEventListener("lostpointercapture", save);
  handle.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    height = layout(panel.offsetHeight + (event.key === "ArrowUp" ? 16 : -16));
    save();
  });
  // Shrinking the viewport must not overwrite the user's preferred height.
  window.addEventListener("resize", () => layout());
  const togglePanel = () => {
    content.hidden = !content.hidden;
    layout();
    save();
    tellFailures();
    loadHistory();
  };
  // The whole bar folds the panel; its heading is the button for the keyboard.
  panel.querySelector(".panel-bar").addEventListener("click", togglePanel);

  // Journal entries follow below the tasks, once per page load.
  const historyView = panel.querySelector("#panel-history");
  const note = historyView.querySelector('[role="status"]');
  const table = historyView.querySelector("table");
  const entries = table.querySelector("tbody");
  const moment = (at) => {
    const time = document.createElement("time");
    time.dateTime = time.title = at;
    return time;
  };
  let asked = false;
  // Reading starts journalctl, so nobody asks for entries that are out of view.
  const loadHistory = async () => {
    if (asked || content.hidden || document.hidden) return;
    asked = true;
    note.textContent = "Loading earlier events…";
    try {
      const response = await fetch("/api/v1/history");
      if (response.status === 401) {
        note.textContent = "Signed out. Reload the page to sign in again.";
        return;
      }
      if (!response.ok) throw new Error();
      const { history, observed_at } = await response.json();
      if (history.error === "denied") {
        note.textContent =
          "The account running Zino cannot read the system journal. Live tasks remain available.";
        return;
      }
      if (history.error || !Array.isArray(history.data)) throw new Error();
      for (const {
        time,
        source,
        unit,
        pool,
        message,
      } of history.data.reverse()) {
        const row = entries.insertRow();
        if (typeof time !== "string") throw new Error();
        row.insertCell().append(moment(time));
        for (const value of [source, unit ?? pool ?? "", message]) {
          if (typeof value !== "string") throw new Error();
          row.insertCell().textContent = value;
        }
      }
      table.hidden = !history.data.length;
      note.textContent = table.hidden
        ? "No earlier events."
        : "Earlier events, newest first.";
      if (observed_at) note.append(" Read ", moment(observed_at), ".");
      zino.localTimes(historyView);
    } catch {
      entries.replaceChildren();
      note.textContent =
        "Could not load earlier events. Reload the page to try again.";
    }
  };
  window.addEventListener("load", loadHistory);
  document.addEventListener("visibilitychange", loadHistory);
  toggle.hidden = false;
  toggle.nextElementSibling.hidden = true;
  layout();
  tellFailures();

  if (!window.EventSource) return;
  const stream = panel.querySelector("[data-stream]");
  const say = (text) => {
    stream.textContent = text;
  };
  // The server renders the rows. One request runs at a time, and a change meanwhile repeats it.
  let changed = false;
  let loading = false;
  const refresh = async () => {
    changed = true;
    if (loading) return;
    loading = true;
    try {
      while (changed) {
        changed = false;
        const reply = await fetch("/tasks");
        if (!reply.ok) throw new Error();
        const html = await reply.text();
        const news = new DOMParser().parseFromString(html, "text/html");
        const focused = document.activeElement?.id;
        for (const id of ["panel-summary", "task-list"]) {
          document.getElementById(id).replaceWith(news.getElementById(id));
        }
        zino.localTimes(panel);
        window.htmx?.process(document.getElementById("task-list"));
        if (focused && document.activeElement === document.body)
          document.getElementById(focused)?.focus();
        window.zinoSort?.(panel);
        tellFailures();
      }
      if (source.readyState === EventSource.OPEN) say("Live.");
    } catch {
      say("Could not load the tasks.");
    } finally {
      loading = false;
    }
  };

  let source = null;
  // Browsers open few connections per host, so a hidden tab must not hold one.
  const connect = () => {
    source = new EventSource("/api/v1/events");
    source.addEventListener("open", () => say("Live."));
    for (const name of ["snapshot", "task", "operation", "removed", "status"]) {
      source.addEventListener(name, refresh);
    }
    source.addEventListener("error", () => {
      say(
        source.readyState === EventSource.CLOSED
          ? "Updates stopped. Reload the page to sign in again."
          : "Reconnecting…",
      );
    });
  };
  let signedOut = false;
  document.addEventListener("visibilitychange", () => {
    if (signedOut) return;
    source?.close();
    if (!document.hidden) connect();
  });
  if (!document.hidden) connect();

  // A visible page counts as activity; a hidden one does not (ADR 0018).
  const timer = setInterval(
    async () => {
      if (document.visibilityState !== "visible") return;
      try {
        const reply = await fetch("/api/v1/keepalive", { method: "POST" });
        if (reply.status === 401) {
          signedOut = true;
          clearInterval(timer);
          source.close();
          say("Signed out. Reload the page to sign in again.");
        } else if (!reply.ok) say("Session keepalive failed.");
      } catch {
        say("Cannot reach the server.");
      }
    },
    5 * 60 * 1000,
  );
})();
