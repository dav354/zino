// Load charts on the dashboard: averages, peaks and the current values.
"use strict";

(() => {
  let stop = null;

  const { iec } = window.zino;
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
      devices: "disks",
      noun: "disk",
      extra: ["busy", "Busy", percent],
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
      devices: "network",
      noun: "interface",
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
  // The next power of two leaves the scale still while a rate moves. The floor of 4 KiB/s
  // keeps an idle link flat.
  const scale = (value) => {
    let top = 2 ** 12;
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
    const classes = ["first", "second"];
    let range = "hour";
    try {
      const saved = sessionStorage.getItem("zino.range");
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

    let open = [];
    try {
      open = (sessionStorage.getItem("zino.devices") ?? "").split(",");
    } catch {
      // See above.
    }
    const strips = charts.map((chart, i) => {
      const strip = document.createElement("div");
      strip.className = "strip";
      strip.dataset.chart = chart.name;
      const side = document.createElement("div");
      const label = document.createElement("div");
      const plot = document.createElement("div");
      plot.className = "chart";
      const table = document.createElement("table");
      side.append(label);
      strip.append(side, plot, table);
      place.append(strip);
      const last = i === charts.length - 1;
      const made = { chart, label, plot, table, last, chosen: new Map() };
      if (chart.devices) {
        const button = document.createElement("button");
        button.type = "button";
        button.className = "disclose";
        button.hidden = true;
        button.ariaExpanded = String(open.includes(chart.name));
        button.addEventListener("click", () => {
          button.ariaExpanded = String(button.ariaExpanded !== "true");
          const names = strips.filter(isOpen).map((s) => s.chart.name);
          try {
            sessionStorage.setItem("zino.devices", names.join());
          } catch {
            // See above.
          }
          draw(made);
          if (isOpen(made)) load();
        });
        side.append(button);
        made.button = button;
      }
      return made;
    });
    const isOpen = ({ button }) => button?.ariaExpanded === "true";

    // The devices of a chart, each with the color it keeps. Hardware comes first. Other
    // devices repeat its traffic, and a host can have a volume for every virtual machine.
    const list = (strip) => {
      const { chart, chosen, button } = strip;
      if (!button) return [];
      const rows = sample[chart.devices].data ?? [];
      const real = rows.filter((d) => d.hardware);
      const all =
        chart.devices === "disks" && real.length
          ? real
          : [...real, ...rows.filter((d) => !d.hardware)];
      button.hidden = all.length === 0;
      button.textContent = `${all.length} ${chart.noun}${all.length === 1 ? "" : "s"}`;
      if (!isOpen(strip)) return [];
      return all.map((d, i) => ({
        name: d.name,
        color: i < 8 ? `device-${i + 1}` : "device-more",
        shown: chosen.get(d.name) ?? (d.hardware || real.length === 0),
      }));
    };

    // Rows stay while their values change, so that a focused name keeps the focus.
    const legend = (strip, devices, at, stamp, average) => {
      const { chart, chosen, table } = strip;
      const names = devices.map((d) => d.name).join("\n");
      if (table.dataset.names !== names) {
        table.dataset.names = names;
        const head = document.createElement("tr");
        for (const text of [
          "",
          ...chart.series.map(([, title]) => title),
          ...(chart.extra ? [chart.extra[1]] : []),
        ]) {
          const th = document.createElement("th");
          if (text) th.className = "num";
          th.textContent = text;
          head.append(th);
        }
        const rows = ["", ...devices.map((d) => d.name)].map((name) => {
          const row = document.createElement("tr");
          const key = document.createElement("th");
          if (name) {
            row.dataset.device = name;
            const button = document.createElement("button");
            button.type = "button";
            button.addEventListener("click", () => {
              chosen.set(name, button.ariaPressed !== "true");
              draw(strip);
            });
            const point = (to) => () => {
              strip.focus = to;
              draw(strip);
            };
            row.addEventListener("pointerenter", point(name));
            row.addEventListener("pointerleave", point(null));
            key.append(button);
          } else key.textContent = "Total";
          row.append(key);
          for (let i = 1; i < head.children.length; i += 1) {
            row.insertCell().className = "num";
          }
          return row;
        });
        table.replaceChildren(head, ...rows);
      }
      const [head, total, ...rows] = table.rows;
      head.cells[0].textContent = stamp;
      const value = (name) =>
        at == null ? sample.now[name] : average(name)[at];
      const put = (row, suffix) => {
        const series = [
          ...chart.series.map(([name]) => [name, chart.format]),
          ...(chart.extra && suffix ? [[chart.extra[0], chart.extra[2]]] : []),
        ];
        series.forEach(([name, format], i) => {
          const v = value(name + suffix);
          row.cells[i + 1].textContent = v == null ? "no data" : format(v);
        });
      };
      put(total, "");
      devices.forEach((device, i) => {
        const button = rows[i].cells[0].firstChild;
        button.className = `key ${device.color}`;
        button.textContent = device.name;
        button.ariaPressed = String(device.shown);
        put(rows[i], `:${device.name}`);
      });
    };

    const draw = (strip) => {
      const { chart, label, plot, table, last } = strip;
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
      const count = 120;
      const empty = Array(count).fill(null);
      const devices = list(strip);
      const split = devices.length > 0;
      const averageOf = (name) => history.series[name]?.average ?? empty;
      const average = chart.series.map(([name]) => averageOf(name));
      const peak = chart.series.map(
        ([name]) => history.series[name]?.peak ?? empty,
      );
      const parts = devices
        .filter((d) => d.shown)
        .flatMap((d) =>
          chart.series.map(([name], k) => ({
            class: `${d.color} average`,
            dim: strip.focus != null && strip.focus !== d.name,
            values: averageOf(`${name}:${d.name}`).map((v) =>
              v == null || k === 0 ? v : -v,
            ),
          })),
        );
      const width = plot.clientWidth;
      const axis = last ? 18 : 2;
      const height = (split ? 208 : chart.mirror ? 136 : 104) + axis;
      const left = 68;
      const above = 6;
      const top =
        chart.top?.(sample) ??
        scale(
          Math.max(
            0,
            ...known((split ? parts.map((p) => p.values) : peak).flat()).map(
              Math.abs,
            ),
          ),
        );
      // Little traffic downwards needs little room; both halves keep one scale.
      const below = Math.max(
        top / 4,
        scale(Math.max(0, ...known(peak.at(-1)))),
      );
      const bottom = !chart.mirror ? 0 : split ? -top : -below;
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
      for (const v of chart.mirror ? [top, 0, bottom] : [top, top / 2, 0]) {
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
      for (const part of parts) {
        const d = lines(part.values, x, y);
        picture.append(
          svg("path", { class: `${part.class}${part.dim ? " dim" : ""}`, d }),
        );
      }
      let base = empty.map(() => 0);
      (split ? [] : average).forEach((values, k) => {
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
      const cursor = svg("line", { y1: 0, y2: height - axis, class: "cursor" });
      plot.replaceChildren(picture);

      const show = (v) => (v == null ? "no data" : chart.format(v));
      const stamp = (d) =>
        shown === "hour" || shown === "six_hours"
          ? clock(d)
          : `${day(d)} ${clock(d)}`;
      // Moving the crosshair changes only the cursor and the selected readings.
      let previousPoint;
      strip.point = () => {
        const at = hover == null ? null : Math.round(hover * (count - 1));
        if (at === previousPoint) return;
        previousPoint = at;
        if (at == null) cursor.remove();
        else {
          cursor.setAttribute("x1", x(at));
          cursor.setAttribute("x2", x(at));
          if (!cursor.isConnected) picture.append(cursor);
        }
        const when = at == null ? "Now" : stamp(time(at));
        if (split) return legend(strip, devices, at, when, averageOf);
        table.rows[0].cells[1].textContent = when;
        chart.series.forEach(([name], k) => {
          table.rows[k + 1].cells[1].textContent = show(
            at == null ? sample.now[name] : average[k][at],
          );
        });
      };
      if (split) return strip.point();
      delete table.dataset.names;
      const head = document.createElement("tr");
      for (const text of ["", "Now", "Average", "Peak"]) {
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
          null,
          history.series[name]?.mean,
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
      strip.point();
    };
    const drawAll = () => strips.forEach(draw);

    let request = 0;
    const load = async () => {
      const current = ++request;
      const wanted = range;
      const devices = strips.some(isOpen) ? "?devices" : "";
      try {
        const response = await fetch(
          `/api/v1/metrics/history/${wanted}${devices}`,
          {
            headers: { Accept: "application/json" },
          },
        );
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
        sessionStorage.setItem("zino.range", range);
      } catch {
        // See above.
      }
      load();
    });
    choose(range);
    ranges.hidden = false;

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
      strips.forEach((s) => s.point?.());
    });
    place.addEventListener("pointerleave", () => {
      hover = null;
      strips.forEach((s) => s.point?.());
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
        // Let the stream advance the chart; retry failed history reads every 30 s.
        const step = failure ? 30 : history?.step_seconds;
        const bucket = (date) => Math.floor(Date.parse(date) / (1000 * step));
        if (observed && step && bucket(observed) !== bucket(sample.observed_at))
          load();
        observed = sample.observed_at;
        box.dataset.stale = "false";
        describe();
        status.title = `Sampled ${observed}`;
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
