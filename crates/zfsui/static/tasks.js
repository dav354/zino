// Live task panel. The server-rendered rows stay correct without this script.
"use strict";

(() => {
  const panel = document.querySelector("[data-tasks]");
  if (!panel) return;
  const content = panel.querySelector("#panel-body");
  const list = panel.querySelector("#task-list");
  const toggle = panel.querySelector("#panel-toggle");
  const handle = panel.querySelector("#panel-resize");
  const key = "zfsui.panel";
  let height = 160;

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
  };
  // The whole bar folds the panel; its heading is the button for the keyboard.
  panel.querySelector(".panel-bar").addEventListener("click", togglePanel);

  // Journal entries load below the tasks, and only when asked for.
  const historyView = panel.querySelector("#panel-history");
  const more = historyView.querySelector("button");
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
      const time = observed_at ? ` as of ${observed_at}` : "";
      note.textContent = `Journal${time}. ${table.hidden ? "No entries." : "Newest first."}`;
    } catch {
      if (id !== request) return;
      entries.replaceChildren();
      note.textContent = "Could not load history. Try again.";
    }
  };
  more.addEventListener("click", () => {
    more.textContent = "Reload earlier events";
    loadHistory(++request);
  });
  more.hidden = false;
  toggle.hidden = false;
  toggle.nextElementSibling.hidden = true;
  layout();

  if (!window.EventSource) return;
  const body = list.querySelector("tbody");
  const stream = panel.querySelector("[data-stream]");
  const empty = panel.querySelector("[data-no-tasks]");
  const tasks = new Map();
  const operations = new Map();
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
  const kinds = {
    scrub: "Scrub",
    resilver: "Resilver",
    trim: "TRIM",
    expansion: "RAIDZ expansion",
  };
  const origin = (o) =>
    o.type === "unit" ? o.unit : o.type === "external" ? "External" : unknown;
  const progress = (t) =>
    t.total_bytes === 0
      ? unknown
      : `${((Math.min(t.done_bytes, t.total_bytes) * 100) / t.total_bytes).toFixed(1)} % (${iec(t.done_bytes)} of ${iec(t.total_bytes)})`;

  const active = (t) => t.state === "running" || t.state === "paused";
  const colors = { cancelled: "warn", failed: "bad" };
  const span = (field, text, className) => {
    const element = document.createElement("span");
    if (field) element.dataset.field = field;
    if (className) element.className = className;
    element.append(...[text].flat());
    return element;
  };
  const cells = (t) => {
    const status = [
      span("state", t.stale ? `${t.state} (stale)` : t.state, colors[t.state]),
      " ",
      span("progress", progress(t)),
    ];
    if (active(t)) {
      const rate = t.rate_bytes_per_second;
      status.push(
        " ",
        span(
          null,
          [
            "rate ",
            span("rate", rate == null ? unknown : `${iec(rate)}/s`),
            ", time left ",
            span(
              "remaining",
              t.eta_seconds == null ? unknown : duration(t.eta_seconds),
            ),
          ],
          "muted",
        ),
      );
    }
    const account = [", account ", span("actor", t.actor ?? unknown)];
    return [
      ["started", [t.started_at ?? unknown]],
      ["kind", [kinds[t.kind] ?? t.kind]],
      ["target", [t.pool]],
      [null, [span("origin", origin(t.origin)), span(null, account, "muted")]],
      [null, status],
    ];
  };

  // A change applied through zfsui reports a result but no progress.
  const change = (o) => [
    ["started", [o.started_at ?? unknown]],
    ["kind", [o.label]],
    ["target", [o.target]],
    [
      null,
      [
        span("origin", "zfsui"),
        span(null, [", account ", span("actor", o.account)], "muted"),
      ],
    ],
    [
      null,
      [
        span(
          "state",
          o.outcome,
          o.outcome === unknown ? "warn" : colors[o.outcome],
        ),
        " ",
        span("progress", o.note),
      ],
    ],
  ];

  // The same sentence as the server's for the first paint.
  const summary = (rows) => {
    const running = rows.filter(active);
    if (!running.length) return "Nothing running";
    const named = running.slice(0, 2).map((t) => {
      if (t.label) return t.label;
      const share =
        (Math.min(t.done_bytes, t.total_bytes) * 100) / t.total_bytes;
      const done = t.total_bytes ? ` ${share.toFixed(0)} %` : "";
      return `${kinds[t.kind] ?? t.kind} ${t.pool}${done}`;
    });
    const count = running.length > 1 ? `${running.length} running: ` : "";
    const rest = running.length > 2 ? ` and ${running.length - 2} more` : "";
    return `${count}${named.join(", ")}${rest}`;
  };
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
    const changes = [...operations.values()].reverse();
    const rows = [
      ...changes.map((o) => ({ ...o, state: o.outcome, stale: false })),
      ...tasks.values(),
    ].sort(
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
        for (const [field, content] of t.label ? change(t) : cells(t)) {
          const td = document.createElement("td");
          if (field) td.dataset.field = field;
          td.append(...content);
          tr.append(td);
        }
        if (panel.dataset.writes === "true") {
          tr.append(t.label ? document.createElement("td") : maintenance(t));
        }
        return tr;
      }),
    );
    empty.dataset.noTasks = String(rows.length === 0);
    panel.querySelector("#panel-summary").textContent = summary(rows);
    window.zfsuiSort?.(list);
  };
  const say = (text) => {
    stream.textContent = text;
  };

  let source = null;
  let last = { error: null, pool_errors: {} };
  const status = (reading) => {
    last = reading;
    panel.querySelector("[data-task-note]")?.remove();
    const pools = Object.entries(reading.pool_errors);
    empty.hidden = Boolean(reading.error) || pools.length > 0;
    if (reading.error) say(`Last reading failed: ${reading.error}.`);
    else if (pools.length)
      say(`Unreadable: ${pools.map((p) => p.join(" ")).join(", ")}.`);
    else say("Live.");
  };
  // Browsers open few connections per host, so a hidden tab must not hold one.
  const connect = () => {
    source = new EventSource("/api/v1/events");
    source.addEventListener("open", () => status(last));
    source.addEventListener("snapshot", (event) => {
      const data = JSON.parse(event.data);
      tasks.clear();
      for (const t of data.tasks) tasks.set(t.id, t);
      operations.clear();
      for (const o of data.operations) operations.set(o.id, o);
      render();
      status(data);
    });
    source.addEventListener("task", (event) => {
      const t = JSON.parse(event.data);
      tasks.set(t.id, t);
      render();
    });
    source.addEventListener("operation", (event) => {
      const o = JSON.parse(event.data);
      operations.set(o.id, o);
      // The server keeps as many.
      if (operations.size > 100) {
        operations.delete(operations.keys().next().value);
      }
      render();
    });
    source.addEventListener("removed", (event) => {
      tasks.delete(JSON.parse(event.data).id);
      render();
    });
    source.addEventListener("status", (event) => {
      status(JSON.parse(event.data));
    });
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
