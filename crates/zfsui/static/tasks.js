// Live task panel. The server-rendered rows stay correct without this script.
"use strict";

(() => {
  const panel = document.querySelector("[data-tasks]");
  if (!panel || !window.EventSource) return;
  const body = panel.querySelector("tbody");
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
  if (panel.dataset.keepalive === "true") {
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
