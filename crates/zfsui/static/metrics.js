// Load charts on the dashboard: averages, peaks and the current values.
"use strict";

(() => {
  let stop = null;

  // Same rules as the server: binary units with one decimal.
  const iec = (bytes) => {
    if (bytes < 1024) return `${Math.round(bytes)} B`;
    const units = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    let value = bytes / 1024;
    let unit = 0;
    while (value >= 1024 && unit < units.length - 1) {
      value /= 1024;
      unit += 1;
    }
    return `${value.toFixed(1)} ${units[unit]}`;
  };
  const unknown = "unknown";
  const rate = (v) => (v == null ? unknown : `${iec(v)}/s`);
  const percent = (v) => (v == null ? unknown : `${v.toFixed(1)} %`);
  const failed = (e) => `unavailable (${String(e).replaceAll("_", " ")})`;
  // Each source carries data or its own error.
  const part = (section, show) =>
    section.error ? failed(section.error) : show(section.data);
  const pressure = (p) =>
    `Pressure ${part(p, (d) => percent(d.some_avg10_percent))}`;

  // `mirror` draws the second series downwards; `stack` puts it on the first.
  const charts = [
    {
      name: "CPU",
      series: [["cpu", "Busy"]],
      format: percent,
      top: () => 100,
      notes: (s) => [
        ...(s.cpu.error ? [failed(s.cpu.error)] : []),
        pressure(s.pressure.cpu),
      ],
    },
    {
      name: "Memory",
      series: [
        ["arc", "ARC"],
        ["other", "Other use"],
      ],
      stack: true,
      format: iec,
      top: (s) => s.memory.data?.total_bytes,
      limit: (s) => s.arc.data?.max_bytes,
      notes: (s) => [
        part(
          s.memory,
          (d) => `${iec(d.available_bytes)} of ${iec(d.total_bytes)} free`,
        ),
        `ARC limit ${part(s.arc, (d) => iec(d.max_bytes))}`,
        ...(s.arc.data?.hit_percent == null
          ? []
          : [`ARC hits ${percent(s.arc.data.hit_percent)}`]),
        pressure(s.pressure.memory),
      ],
    },
    {
      name: "Disks",
      series: [
        ["disk_read", "Read"],
        ["disk_write", "Write"],
      ],
      mirror: true,
      format: rate,
      notes: (s) => [
        ...(s.disks.error ? [failed(s.disks.error)] : []),
        pressure(s.pressure.io),
      ],
    },
    {
      name: "Network",
      series: [
        ["net_receive", "Receive"],
        ["net_send", "Send"],
      ],
      mirror: true,
      format: rate,
      notes: (s) => (s.network.error ? [failed(s.network.error)] : []),
    },
  ];

  const svg = (name, attributes, text) => {
    const element = document.createElementNS(
      "http://www.w3.org/2000/svg",
      name,
    );
    for (const [key, value] of Object.entries(attributes)) {
      element.setAttribute(key, value);
    }
    if (text != null) element.textContent = text;
    return element;
  };
  const known = (values) => values.filter((v) => v != null);
  const mean = (values) => {
    const found = known(values);
    return found.length
      ? found.reduce((a, b) => a + b, 0) / found.length
      : null;
  };
  // The next power of two leaves the scale still while a rate moves.
  const scale = (value) => {
    let top = 2 ** 20;
    while (top < value) top *= 2;
    return top;
  };

  // Times follow the browser's clock and time zone.
  const pad = (n) => String(n).padStart(2, "0");
  const clock = (d) => `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  const day = (d) =>
    d.toLocaleDateString("en", { day: "numeric", month: "short" });
  const every = {
    hour: 600,
    six_hours: 3600,
    day: 10800,
    week: 86400,
    month: 5 * 86400,
  };

  const lines = (values, x, y) => {
    let path = "";
    let pen = "M";
    values.forEach((v, i) => {
      if (v == null) pen = "M";
      else {
        path += `${pen}${x(i)},${y(v)}`;
        pen = "L";
      }
    });
    return path;
  };
  // The area between two curves; a gap in the data splits it.
  const band = (low, high, x, y) => {
    let path = "";
    for (let start = 0; start < low.length; start += 1) {
      if (low[start] == null) continue;
      let end = start;
      while (end + 1 < low.length && low[end + 1] != null) end += 1;
      const points = [];
      for (let i = start; i <= end; i += 1)
        points.push(`${x(i)},${y(high[i])}`);
      for (let i = end; i >= start; i -= 1) points.push(`${x(i)},${y(low[i])}`);
      path += `M${points.join("L")}Z`;
      start = end;
    }
    return path;
  };

  const start = (box) => {
    const status = box.querySelector("[data-metrics-status]");
    const place = box.querySelector("[data-charts]");
    const ranges = box.querySelector(".segments");
    const devices = box.querySelector("[data-metrics-devices]");
    const classes = ["first", "second"];
    let range = "hour";
    try {
      const saved = sessionStorage.getItem("zfsui.range");
      if (Object.hasOwn(every, saved)) range = saved;
    } catch {
      // Tab storage can be blocked; the range then starts over.
    }
    let sample = null;
    let history = null;
    // The range the loaded history covers, which can lag behind the chosen one.
    let shown = range;
    let failure = null;
    const describe = () => {
      let text = "Line: average. Shading: peak.";
      // The empty part before the first reading is no outage.
      if (history?.since > history?.end - 120 * history?.step_seconds) {
        const first = new Date(history.since * 1000);
        text += ` Measured since ${day(first)}, ${clock(first)}.`;
      }
      status.textContent = failure ?? text;
    };
    let hover = null;

    const strips = charts.map((chart, i) => {
      const strip = document.createElement("div");
      strip.className = "strip";
      strip.dataset.chart = chart.name;
      const label = document.createElement("div");
      const plot = document.createElement("div");
      plot.className = "chart";
      const table = document.createElement("table");
      strip.append(label, plot, table);
      place.append(strip);
      return { chart, label, plot, table, last: i === charts.length - 1 };
    });

    const draw = ({ chart, label, plot, table, last }) => {
      if (!sample || !history) return;
      const title = document.createElement("strong");
      title.textContent = chart.name;
      label.replaceChildren(
        title,
        ...chart.notes(sample).map((text) => {
          const small = document.createElement("small");
          small.textContent = text;
          return small;
        }),
      );

      const { end, step_seconds: step } = history;
      const data = chart.series.map(([name]) => history.series[name]);
      const count = 120;
      const empty = Array(count).fill(null);
      const average = data.map((d) => d?.average ?? empty);
      const peak = data.map((d) => d?.peak ?? empty);
      const width = plot.clientWidth;
      const axis = last ? 18 : 2;
      const height = (chart.mirror ? 88 : 66) + axis;
      const left = 68;
      const above = 6;
      const top =
        chart.top?.(sample) ?? scale(Math.max(0, ...known(peak.flat())));
      const bottom = chart.mirror ? -top : 0;
      const x = (i) =>
        (left + (i / (count - 1)) * (width - left - 1)).toFixed(1);
      const y = (v) =>
        (
          above +
          ((top - v) / (top - bottom)) * (height - axis - above)
        ).toFixed(1);
      const time = (i) => new Date((end - (count - 1 - i) * step) * 1000);

      const picture = svg("svg", {
        viewBox: `0 0 ${width} ${height}`,
        height,
        role: "img",
        "aria-label": `${chart.name} load over time`,
      });
      let previous = null;
      for (let i = 0; i < count; i += 1) {
        const at = time(i);
        const local = at.getTime() / 1000 - at.getTimezoneOffset() * 60;
        const mark = Math.floor(local / every[shown]);
        if (previous != null && mark !== previous) {
          picture.append(
            svg("line", { x1: x(i), x2: x(i), y1: above, y2: height - axis }),
          );
          if (last && x(i) < width - 16) {
            const text =
              shown === "week" || shown === "month" ? day(at) : clock(at);
            picture.append(
              svg(
                "text",
                { x: x(i), y: height - 3, "text-anchor": "middle" },
                text,
              ),
            );
          }
        }
        previous = mark;
      }
      for (const v of chart.mirror ? [top, 0, -top] : [top, top / 2, 0]) {
        picture.append(
          svg("line", {
            x1: left,
            x2: width,
            y1: y(v),
            y2: y(v),
            class: v === 0 ? "zero" : "grid",
          }),
          svg(
            "text",
            { x: left - 6, y: Number(y(v)) + 4, "text-anchor": "end" },
            v === 0 ? "0" : chart.format(Math.abs(v)).replace(".0", ""),
          ),
        );
      }
      let base = empty.map(() => 0);
      average.forEach((values, k) => {
        const sign = chart.mirror && k === 1 ? -1 : 1;
        const line = values.map((v, i) =>
          v == null || base[i] == null ? null : base[i] + sign * v,
        );
        const from = base.map((v, i) => (line[i] == null ? null : v));
        const paths = [["area", band(from, line, x, y)]];
        // Peaks of stacked series need not fall together, so only the table has them.
        if (!chart.stack) {
          const high = peak[k].map((v) => (v == null ? null : sign * v));
          paths.push(["peak", band(line, high, x, y)]);
        }
        paths.push(["average", lines(line, x, y)]);
        for (const [name, d] of paths) {
          picture.append(svg("path", { class: `${classes[k]} ${name}`, d }));
        }
        if (chart.stack) base = line;
      });
      const limit = chart.limit?.(sample);
      if (limit && limit < top) {
        picture.append(
          svg("line", {
            x1: left,
            x2: width,
            y1: y(limit),
            y2: y(limit),
            class: "limit",
          }),
        );
      }
      const at = hover == null ? null : Math.round(hover * (count - 1));
      if (at != null) {
        picture.append(
          svg("line", {
            x1: x(at),
            x2: x(at),
            y1: 0,
            y2: height - axis,
            class: "cursor",
          }),
        );
      }
      plot.replaceChildren(picture);

      const show = (v) => (v == null ? "no data" : chart.format(v));
      const stamp = (d) =>
        shown === "hour" || shown === "six_hours"
          ? clock(d)
          : `${day(d)} ${clock(d)}`;
      const head = document.createElement("tr");
      for (const text of [
        "",
        at == null ? "Now" : stamp(time(at)),
        "Average",
        "Peak",
      ]) {
        const th = document.createElement(text ? "th" : "td");
        if (text) th.className = "num";
        th.textContent = text;
        head.append(th);
      }
      const rows = chart.series.map(([name, title], k) => {
        const row = document.createElement("tr");
        row.dataset.series = name;
        const key = document.createElement("th");
        const swatch = document.createElement("span");
        swatch.className = `key ${classes[k]}`;
        swatch.textContent = title;
        key.append(swatch);
        row.append(key);
        const peaks = known(peak[k]);
        for (const value of [
          at == null ? sample.now[name] : average[k][at],
          mean(average[k]),
          peaks.length ? Math.max(...peaks) : null,
        ]) {
          const td = document.createElement("td");
          td.className = "num";
          td.textContent = show(value);
          row.append(td);
        }
        return row;
      });
      table.replaceChildren(head, ...rows);
    };
    const drawAll = () => strips.forEach(draw);

    const fill = (table, section, cells) => {
      const body = table.tBodies[0];
      body.replaceChildren();
      const rows = section.error ? null : section.data;
      if (!rows || rows.length === 0) {
        const td = body.insertRow().insertCell();
        td.colSpan = 4;
        td.textContent = section.error ? failed(section.error) : "None";
        return;
      }
      for (const row of rows) {
        const tr = body.insertRow();
        tr.dataset.name = row.name;
        cells(row).forEach((text, i) => {
          const td = tr.insertCell();
          if (i) td.className = "num";
          td.textContent = text;
        });
      }
    };
    const list = () => {
      fill(box.querySelector("[data-metrics-network]"), sample.network, (r) => [
        r.name,
        rate(r.rx_bytes_per_second),
        rate(r.tx_bytes_per_second),
      ]);
      fill(box.querySelector("[data-metrics-disks]"), sample.disks, (r) => [
        r.zvol ? `${r.name} (zvol)` : r.name,
        rate(r.read_bytes_per_second),
        rate(r.write_bytes_per_second),
        percent(r.busy_percent),
      ]);
      devices.hidden = false;
    };

    let request = 0;
    const load = async () => {
      const current = ++request;
      const wanted = range;
      try {
        const response = await fetch(`/api/v1/metrics/history/${wanted}`, {
          headers: { Accept: "application/json" },
        });
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        const body = await response.json();
        if (current !== request) return;
        history = body;
        shown = wanted;
        failure = null;
        drawAll();
      } catch (error) {
        if (current !== request) return;
        console.warn("Could not load the metric history.", error);
        failure =
          history == null
            ? "Could not load the history."
            : `Could not load the history. Still showing ${nameOf(shown)}.`;
      }
      if (box.dataset.stale === "false") describe();
    };
    const nameOf = (name) =>
      ranges.querySelector(`[data-range="${name}"]`).textContent.trim();
    const choose = (next) => {
      range = next;
      for (const button of ranges.children) {
        button.ariaPressed = String(button.dataset.range === range);
      }
    };
    ranges.addEventListener("click", ({ target }) => {
      if (!target.dataset.range) return;
      choose(target.dataset.range);
      try {
        sessionStorage.setItem("zfsui.range", range);
      } catch {
        // See above.
      }
      load();
    });
    choose(range);
    ranges.hidden = false;
    const timer = setInterval(() => {
      if (!document.hidden) load();
    }, 10000);

    // One crosshair for all charts.
    place.addEventListener("pointermove", (event) => {
      const plot = event.target.closest(".chart");
      const area = plot?.getBoundingClientRect();
      hover = area
        ? Math.max(
            0,
            Math.min(1, (event.clientX - area.left - 68) / (area.width - 69)),
          )
        : null;
      drawAll();
    });
    place.addEventListener("pointerleave", () => {
      hover = null;
      drawAll();
    });
    const resized = new ResizeObserver(drawAll);
    resized.observe(place);

    let observed = null;
    let source = null;
    // Browsers open few connections per host, so a hidden tab must not hold one.
    const connect = () => {
      source = new EventSource("/api/v1/metrics");
      source.addEventListener("metrics", (event) => {
        sample = JSON.parse(event.data);
        observed = sample.observed_at;
        box.dataset.stale = "false";
        describe();
        status.title = `Sampled ${observed}`;
        list();
        drawAll();
      });
      source.addEventListener("error", () => {
        box.dataset.stale = "true";
        const stale = observed ? ` Values from ${observed} are stale.` : "";
        status.textContent =
          source.readyState === EventSource.CLOSED
            ? `Updates stopped. Reload the page to sign in again.${stale}`
            : `Reconnecting…${stale}`;
      });
    };
    const visible = () => {
      source?.close();
      if (document.hidden) return;
      load();
      connect();
    };
    document.addEventListener("visibilitychange", visible);
    status.textContent = "Connecting…";
    visible();
    return () => {
      document.removeEventListener("visibilitychange", visible);
      source?.close();
      clearInterval(timer);
      resized.disconnect();
    };
  };

  // The dashboard may arrive with a swap and leave with the next one.
  let current = null;
  const attach = () => {
    const box = document.querySelector("[data-metrics]");
    if (box === current) return;
    stop?.();
    current = box;
    stop = box && window.EventSource ? start(box) : null;
  };
  document.addEventListener("htmx:afterSwap", attach);
  attach();
})();
