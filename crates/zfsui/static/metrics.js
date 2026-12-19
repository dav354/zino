// Live host load on the dashboard. Without scripts the section says so.
"use strict";

(() => {
  const box = document.querySelector("[data-metrics]");
  if (!box || !window.EventSource) return;
  const status = box.querySelector("[data-metrics-status]");
  const summary = box.querySelector("[data-metrics-summary]");
  const network = box.querySelector("[data-metrics-network]");
  const disks = box.querySelector("[data-metrics-disks]");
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
  const rate = (v) => (v == null ? unknown : `${iec(v)}/s`);
  const percent = (v) => (v == null ? unknown : `${v.toFixed(1)} %`);
  const failed = (e) => `unavailable (${String(e).replaceAll("_", " ")})`;
  // Each source carries data or its own error.
  const part = (section, show) =>
    section.error ? failed(section.error) : show(section.data);

  const pressure = (p) =>
    part(p, (d) =>
      d.full_avg10_percent == null
        ? `some ${percent(d.some_avg10_percent)}`
        : `some ${percent(d.some_avg10_percent)}, full ${percent(d.full_avg10_percent)}`,
    );
  const fill = (table, section, cells) => {
    const body = table.tBodies[0];
    body.replaceChildren();
    table.hidden = false;
    const rows = section.error ? null : section.data;
    if (!rows || rows.length === 0) {
      const td = body.insertRow().insertCell();
      td.colSpan = 3;
      td.textContent = section.error ? failed(section.error) : "None";
      return;
    }
    for (const row of rows) {
      const tr = body.insertRow();
      tr.dataset.name = row.name;
      for (const text of cells(row)) tr.insertCell().textContent = text;
    }
  };

  let observed = null;
  const render = (s) => {
    const entries = [
      [
        "ARC",
        part(
          s.arc,
          (d) =>
            `${iec(d.size_bytes)} of ${iec(d.target_bytes)} target (maximum ${iec(d.max_bytes)})`,
        ),
      ],
      ["CPU busy", part(s.cpu, (d) => percent(d.busy_percent))],
      ["CPU pressure", pressure(s.pressure.cpu)],
      ["Memory pressure", pressure(s.pressure.memory)],
      ["I/O pressure", pressure(s.pressure.io)],
    ];
    summary.replaceChildren(
      ...entries.flatMap(([label, text]) => {
        const dt = document.createElement("dt");
        const dd = document.createElement("dd");
        dt.textContent = label;
        dd.textContent = text;
        dd.dataset.metric = label;
        return [dt, dd];
      }),
    );
    summary.hidden = false;
    fill(network, s.network, (r) => [
      r.name,
      rate(r.rx_bytes_per_second),
      rate(r.tx_bytes_per_second),
    ]);
    fill(disks, s.disks, (r) => [
      r.zvol ? `${r.name} (zvol)` : r.name,
      rate(r.read_bytes_per_second),
      rate(r.write_bytes_per_second),
    ]);
  };

  const source = new EventSource("/api/v1/metrics");
  source.addEventListener("metrics", (event) => {
    const sample = JSON.parse(event.data);
    render(sample);
    observed = sample.observed_at;
    box.dataset.stale = "false";
    status.textContent = observed
      ? `Sampled ${observed}. Rates cover the last two seconds.`
      : "Synthetic sample.";
  });
  source.addEventListener("error", () => {
    box.dataset.stale = "true";
    const stale = observed ? ` Values from ${observed} are stale.` : "";
    status.textContent =
      source.readyState === EventSource.CLOSED
        ? `Updates stopped. Reload the page to sign in again.${stale}`
        : `Reconnecting…${stale}`;
  });
  status.textContent = "Connecting…";
})();
