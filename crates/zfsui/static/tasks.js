// Live task panel. The server-rendered rows stay correct without this script.
"use strict";

(() => {
  const panel = document.querySelector("[data-tasks]");
  if (!panel) return;
  const content = panel.querySelector("#panel-body");
  const list = panel.querySelector("#task-list");
  const historyView = panel.querySelector("#panel-history");
  const controls = panel.querySelector("#panel-controls");
  const tasksButton = controls.querySelector('[aria-controls="task-list"]');
  const historyButton = controls.querySelector(
    '[aria-controls="panel-history"]',
  );
  const toggle = controls.querySelector('[aria-controls="panel-body"]');
  const handle = panel.querySelector("#panel-resize");
  const live = panel.dataset.keepalive === "true";
  const key = `zfsui.panel.${live ? "serve" : "demo"}`;
  let height = 220;

  try {
    const saved = JSON.parse(sessionStorage.getItem(key));
    if (
      Number.isSafeInteger(saved?.height) &&
      saved.height > 0 &&
      typeof saved.collapsed === "boolean"
    ) {
      height = saved.height;
      content.hidden = saved.collapsed;
    }
  } catch {
    // Invalid or unavailable tab storage must not disable live updates.
    console.warn("Cannot restore task panel layout.");
  }
  const save = () => {
    try {
      sessionStorage.setItem(
        key,
        JSON.stringify({ height, collapsed: content.hidden }),
      );
    } catch {
      console.warn("Cannot save task panel layout in this tab.");
    }
  };
  const layout = (requested = height) => {
    const max = Math.floor(parseFloat(getComputedStyle(panel).maxHeight));
    const min = Math.min(140, max);
    const current = Math.max(min, Math.min(Math.round(requested), max));
    panel.style.height = content.hidden ? "auto" : `${current}px`;
    handle.hidden = content.hidden;
    handle.setAttribute("aria-valuemin", min);
    handle.setAttribute("aria-valuemax", max);
    handle.setAttribute("aria-valuenow", current);
    handle.setAttribute("aria-valuetext", `${current} pixels`);
    toggle.setAttribute("aria-expanded", !content.hidden);
    toggle.textContent = content.hidden ? "Expand" : "Collapse";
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
  };
  toggle.addEventListener("click", togglePanel);

  const note = historyView.querySelector('[role="status"]');
  const table = historyView.querySelector("table");
  const entries = table.querySelector("tbody");
  let request = 0;
  const loadHistory = async (id) => {
    entries.replaceChildren();
    table.hidden = true;
    note.textContent = "Loading history…";
    try {
      const response = await fetch("/api/v1/history");
      if (id !== request) return;
      if (response.status === 401) {
        note.textContent = "Signed out. Reload the page to sign in again.";
        return;
      }
      if (!response.ok) throw new Error();
      const { history, observed_at } = await response.json();
      if (id !== request) return;
      if (history.error === "denied") {
        note.textContent =
          "The account running zfsui cannot read the system journal. Live tasks remain available.";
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
        for (const value of [time, source, unit ?? pool ?? "", message]) {
          if (typeof value !== "string") throw new Error();
          row.insertCell().textContent = value;
        }
      }
      table.hidden = !history.data.length;
      const time = observed_at ? ` at ${observed_at}` : "";
      note.textContent = `History snapshot${time}. ${table.hidden ? "No entries." : "Newest first."}`;
    } catch {
      if (id !== request) return;
      entries.replaceChildren();
      note.textContent = "Could not load history. Reopen History to retry.";
    }
  };
  const select = (showHistory) => {
    if (content.hidden) togglePanel();
    if (list.hidden === showHistory) return;
    list.hidden = showHistory;
    historyView.hidden = !showHistory;
    tasksButton.setAttribute("aria-pressed", !showHistory);
    historyButton.setAttribute("aria-pressed", showHistory);
    content.scrollTo(0, 0);
    // A previous response may still be in flight when History is reopened.
    request++;
    if (showHistory) loadHistory(request);
  };
  tasksButton.addEventListener("click", () => select(false));
  historyButton.addEventListener("click", () => select(true));
  panel.querySelector("h2").hidden = true;
  controls.hidden = false;
  layout();

  if (!window.EventSource) return;
  const body = list.querySelector("tbody");
  const stream = panel.querySelector("[data-stream]");
  const empty = panel.querySelector("[data-no-tasks]");
  const tasks = new Map();
  const unknown = "unknown";

  // Same rules as the server: binary units with one decimal.
  const iec = (bytes) => {
    if (bytes < 1024) return `${bytes} B`;
    const units = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    let value = bytes / 1024;
    let unit = 0;
    while (value >= 1024 && unit < units.length - 1) {
      value /= 1024;
      unit += 1;
    }
    return `${value.toFixed(1)} ${units[unit]}`;
  };
  const duration = (secs) => {
    if (secs < 60) return `${secs} s`;
    if (secs < 3600) return `${Math.floor(secs / 60)} min`;
    return `${Math.floor(secs / 3600)} h ${Math.floor(secs / 60) % 60} min`;
  };
  const kinds = { scrub: "Scrub", resilver: "Resilver", trim: "TRIM" };
  const origin = (o) =>
    o.type === "unit" ? o.unit : o.type === "external" ? "External" : unknown;
  const progress = (t) =>
    t.total_bytes === 0
      ? unknown
      : `${((Math.min(t.done_bytes, t.total_bytes) * 100) / t.total_bytes).toFixed(1)} % (${iec(t.done_bytes)} of ${iec(t.total_bytes)})`;

  const cells = (t) => ({
    started: t.started_at ?? unknown,
    origin: origin(t.origin),
    actor: t.actor ?? unknown,
    target: t.pool,
    kind: kinds[t.kind] ?? t.kind,
    progress: progress(t),
    rate:
      t.rate_bytes_per_second == null
        ? unknown
        : `${iec(t.rate_bytes_per_second)}/s`,
    remaining: t.eta_seconds == null ? unknown : duration(t.eta_seconds),
    state: t.stale ? `${t.state} (stale)` : t.state,
  });

  const active = (t) => t.state === "running" || t.state === "paused";
  // Live replacements keep the same preview forms as the server-rendered rows.
  const maintenance = (t) => {
    const cell = document.createElement("td");
    if (
      t.stale ||
      !active(t) ||
      !/^[A-Za-z][A-Za-z0-9_.:-]{0,254}$/.test(t.pool)
    )
      return cell;
    const paused = t.state === "paused";
    const add = (op, label) => {
      const form = document.createElement("form");
      form.method = "post";
      form.action = `/pools/${encodeURIComponent(t.pool)}/maintenance`;
      const button = document.createElement("button");
      button.type = "submit";
      button.name = "op";
      button.value = op;
      button.textContent = label;
      form.append(button);
      cell.append(form);
    };
    if (t.kind === "scrub") {
      if (paused) add("scrub.start", "Resume scrub");
      else add("scrub.pause", "Pause scrub");
      add("scrub.stop", "Stop scrub");
    } else if (t.kind === "trim") {
      if (paused) add("trim.start", "Resume TRIM");
      else add("trim.suspend", "Suspend TRIM");
      add("trim.cancel", "Cancel TRIM");
    }
    return cell;
  };
  const render = () => {
    const rows = [...tasks.values()].sort(
      (a, b) =>
        active(b) - active(a) ||
        (b.started_at ?? "").localeCompare(a.started_at ?? ""),
    );
    body.replaceChildren(
      ...rows.map((t) => {
        const tr = document.createElement("tr");
        tr.dataset.task = t.id;
        tr.dataset.state = t.state;
        tr.dataset.stale = String(t.stale);
        for (const [field, text] of Object.entries(cells(t))) {
          const td = document.createElement("td");
          td.dataset.field = field;
          td.textContent = text;
          tr.append(td);
        }
        if (panel.dataset.writes === "true") tr.append(maintenance(t));
        return tr;
      }),
    );
    empty.dataset.noTasks = String(rows.length === 0);
  };
  const say = (text) => {
    stream.textContent = text;
  };

  const source = new EventSource("/api/v1/events");
  let lastError = null;
  const status = (error) => {
    lastError = error;
    panel.querySelector("[data-task-note]")?.remove();
    empty.hidden = Boolean(error);
    say(error ? `Last reading failed: ${error}.` : "Live.");
  };
  source.addEventListener("open", () => status(lastError));
  source.addEventListener("snapshot", (event) => {
    const data = JSON.parse(event.data);
    tasks.clear();
    for (const t of data.tasks) tasks.set(t.id, t);
    render();
    status(data.error);
  });
  source.addEventListener("task", (event) => {
    const t = JSON.parse(event.data);
    tasks.set(t.id, t);
    render();
  });
  source.addEventListener("removed", (event) => {
    tasks.delete(JSON.parse(event.data).id);
    render();
  });
  source.addEventListener("status", (event) => {
    status(JSON.parse(event.data).error);
  });
  source.addEventListener("error", () => {
    say(
      source.readyState === EventSource.CLOSED
        ? "Updates stopped. Reload the page to sign in again."
        : "Reconnecting…",
    );
  });

  // A visible page counts as activity; a hidden one does not (ADR 0018).
  if (live) {
    const timer = setInterval(
      async () => {
        if (document.visibilityState !== "visible") return;
        try {
          const reply = await fetch("/api/v1/keepalive", { method: "POST" });
          if (reply.status === 401) {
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
  }
})();
