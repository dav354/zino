// Load charts of the host, a pool or a disk, and the temperatures of disks.
"use strict";

(() => {
  let stop = null;

  const { iec } = window.zino;
  const unknown = "unknown";
  const rate = (v) => (v == null ? unknown : `${iec(v)}/s`);
  const percent = (v) => (v == null ? unknown : `${v.toFixed(1)} %`);
  const celsius = (v) => `${v} °C`;
  const failed = (e) => `unavailable (${String(e).replaceAll("_", " ")})`;
  // Each source carries data or its own error.
  const part = (section, show) =>
    section.error ? failed(section.error) : show(section.data);
  const errors = (section) => (section.error ? [failed(section.error)] : []);
  const pressure = (p) =>
    `pressure ${part(p, (d) => percent(d.some_avg10_percent))}`;

  const disks = {
    series: [
      ["disk_read", "Read"],
      ["disk_write", "Write"],
    ],
    format: rate,
    devices: "disks",
    noun: "disk",
    extra: ["busy", "Busy", percent],
  };
  // What each page shows. `stack` puts the second series on the first.
  const pages = {
    host: [
      {
        name: "CPU",
        series: [["cpu", "Busy"]],
        format: percent,
        top: () => 100,
        notes: (s) => [...errors(s.cpu), pressure(s.pressure.cpu)],
      },
      {
        name: "Memory",
        series: [
          ["arc", "ARC"],
          ["other", "Other"],
        ],
        stack: true,
        format: iec,
        top: (s) => s.memory.data?.total_bytes,
        limit: (s) => s.arc.data?.max_bytes,
        notes: (s) => [
          part(s.memory, (d) => `${iec(d.available_bytes)} free`),
          ...(s.arc.error ? [`ARC ${failed(s.arc.error)}`] : []),
          ...(s.arc.data?.hit_percent == null
            ? []
            : [`ARC hits ${percent(s.arc.data.hit_percent)}`]),
          // A host with enough memory has none.
          ...(s.pressure.memory.data?.some_avg10_percent === 0
            ? []
            : [pressure(s.pressure.memory)]),
        ],
      },
      {
        ...disks,
        name: "Disks",
        notes: (s) => [...errors(s.disks), pressure(s.pressure.io)],
      },
      {
        name: "Network",
        series: [
          ["net_receive", "Receive"],
          ["net_send", "Send"],
        ],
        format: rate,
        devices: "network",
        noun: "interface",
        notes: (s) => errors(s.network),
      },
    ],
    pool: [{ ...disks, name: "Throughput", notes: (s) => errors(s.disks) }],
    disk: [
      {
        name: "Busy",
        series: [["busy", "Busy"]],
        format: percent,
        top: () => 100,
        notes: (s) => errors(s.disks),
      },
      { ...disks, name: "Throughput", devices: null, notes: () => [] },
    ],
  };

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
  const element = (name, className, text = "") => {
    const made = document.createElement(name);
    made.className = className;
    made.textContent = text;
    return made;
  };
  const known = (values) => values.filter((v) => v != null);
  // Devices without a reading are left out; without any the sum is unknown.
  const sum = (values) => {
    const all = known(values);
    return all.length ? all.reduce((a, b) => a + b, 0) : null;
  };
  // The next power of two leaves the scale still while a rate moves. The floor of 4 KiB/s
  // keeps an idle link flat.
  const scale = (value) => {
    let top = 2 ** 12;
    while (top < value) top *= 2;
    return top;
  };

  // Times follow the browser's clock and time zone.
  const clock = (d) =>
    [d.getHours(), d.getMinutes()]
      .map((n) => String(n).padStart(2, "0"))
      .join(":");
  const day = (d) =>
    d.toLocaleDateString("en-GB", { day: "numeric", month: "short" });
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

  // The labels before the axis grow with the chosen text size.
  const text = parseFloat(getComputedStyle(document.documentElement).fontSize);
  const LEFT = Math.round((68 * text) / 16);
  // Room for the reading above the hover line.
  const ABOVE = 20;
  const AXIS = 18;
  // An empty chart of `count` values between `bottom` and `top`. `time` says when a value was
  // measured, and `every` how many seconds lie between two marks.
  const axes = ({ width, height, count, top, bottom, ...o }) => {
    const x = (i) => (LEFT + (i / (count - 1)) * (width - LEFT - 1)).toFixed(1);
    const y = (v) =>
      (ABOVE + ((top - v) / (top - bottom)) * (height - AXIS - ABOVE)).toFixed(
        1,
      );
    const picture = svg("svg", {
      viewBox: `0 0 ${width} ${height}`,
      height,
      role: "img",
      "aria-label": o.label,
    });
    let previous = null;
    for (let i = 0; i < count; i += 1) {
      const at = o.time(i);
      const local = at.getTime() / 1000 - at.getTimezoneOffset() * 60;
      const mark = Math.floor(local / o.every);
      if (previous != null && mark !== previous) {
        picture.append(
          svg("line", { x1: x(i), x2: x(i), y1: ABOVE, y2: height - AXIS }),
        );
        if (x(i) < width - 16) {
          picture.append(
            svg(
              "text",
              { x: x(i), y: height - 3, "text-anchor": "middle" },
              o.every >= 86400 ? day(at) : clock(at),
            ),
          );
        }
      }
      previous = mark;
    }
    const marks = height < 220 ? 2 : 4;
    for (let mark = 0; mark <= marks; mark += 1) {
      const v = top - ((top - bottom) * mark) / marks;
      picture.append(
        svg("line", {
          x1: LEFT,
          x2: width,
          y1: y(v),
          y2: y(v),
          class: v === Math.max(bottom, 0) ? "zero" : "grid",
        }),
        svg(
          "text",
          { x: LEFT - 6, y: Number(y(v)) + 4, "text-anchor": "end" },
          v === 0 ? "0" : o.format(Math.abs(v)).replace(".0", ""),
        ),
      );
    }
    return { picture, x, y };
  };

  // Each part of the page has its charts and, with `data-disks`, the disks they are about.
  const start = (box) => {
    const status = box.querySelector("[data-metrics-status]");
    const place = box.querySelector("[data-charts]");
    const ranges = box.querySelector(".segments");
    const only = box.dataset.disks?.split(" ");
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
      let text = "";
      // The empty part before the first reading is no outage.
      if (history?.since > history?.end - 120 * history?.step_seconds) {
        const first = new Date(history.since * 1000);
        text = `Measured since ${day(first)}, ${clock(first)}.`;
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
    const strips = pages[box.dataset.metrics].map((chart) => {
      const strip = element("div", "strip");
      strip.dataset.chart = chart.name;
      const bar = element("div", "strip-bar");
      const legend = element("div", "legend");
      const values = chart.series.map(([name, title], k) => {
        const value = document.createElement("b");
        value.dataset.series = name;
        const key = element("span", `key ${classes[k]}`, `${title} `);
        key.append(value);
        return [key, value];
      });
      const more = element("span", "more");
      const notes = document.createElement("span");
      more.append(notes);
      bar.append(element("strong", "", chart.name), more);
      legend.append(...values.map(([key]) => key));
      const plot = element("div", "chart");
      const table = document.createElement("table");
      strip.append(bar, plot, legend, table);
      place.append(strip);
      const made = { chart, notes, plot, table, chosen: new Map() };
      made.values = values.map(([, value]) => value);
      // One disk needs no list of itself.
      if (chart.devices && only?.length !== 1) {
        const button = element("button", "disclose");
        button.type = "button";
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
        more.append(button);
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
      const rows = (sample[chart.devices].data ?? []).filter(
        (d) => !only || only.includes(d.name),
      );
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
    const listDevices = (strip, devices, at, value) => {
      const { chart, chosen, table } = strip;
      const columns = [
        ...chart.series.map(([name, title], k) => [
          name,
          `${title} ${"↑↓"[k]}`,
          chart.format,
        ]),
        ...(chart.extra ? [chart.extra] : []),
      ];
      const names = devices.map((d) => d.name).join("\n");
      if (table.dataset.names !== names) {
        table.dataset.names = names;
        const head = document.createElement("tr");
        for (const text of [
          chart.noun[0].toUpperCase() + chart.noun.slice(1),
          ...columns.map(([, title]) => title),
        ]) {
          head.append(element("th", head.children.length ? "num" : "", text));
        }
        const rows = devices.map(({ name }) => {
          const row = document.createElement("tr");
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
          const key = document.createElement("th");
          key.append(button);
          row.append(key);
          for (const _ of columns) row.insertCell().className = "num";
          return row;
        });
        table.replaceChildren(head, ...rows);
      }
      const [, ...rows] = table.rows;
      devices.forEach((device, i) => {
        const button = rows[i].cells[0].firstChild;
        button.className = `key ${device.color}`;
        button.textContent = device.name;
        button.ariaPressed = String(device.shown);
        columns.forEach(([name, , format], k) => {
          const v = value(`${name}:${device.name}`, at);
          rows[i].cells[k + 1].textContent = v == null ? "no data" : format(v);
        });
      });
    };

    const draw = (strip) => {
      const { chart, plot, table, notes, values } = strip;
      if (!sample || !history) return;
      const { end, step_seconds: step } = history;
      const count = 120;
      const empty = Array(count).fill(null);
      const devices = list(strip);
      const split = devices.length > 0;
      const averageOf = (name) => history.series[name]?.average ?? empty;
      const sources = (name) => only?.map((disk) => `${name}:${disk}`);
      const average = chart.series.map(([name]) => {
        const all = sources(name)?.map(averageOf);
        return all
          ? empty.map((_, i) => sum(all.map((v) => v[i])))
          : averageOf(name);
      });
      // The peaks of several disks need not fall together, so their sum has none.
      const peak = chart.series.map(([name]) => {
        const all = sources(name) ?? [name];
        return (all.length === 1 && history.series[all[0]]?.peak) || empty;
      });
      const highest = Math.max(...known(peak.flat()));
      notes.textContent = [
        ...(Number.isFinite(highest) && !chart.stack
          ? [`peak ${chart.format(highest)}`]
          : []),
        ...chart.notes(sample),
      ].join(" · ");

      const parts = devices
        .filter((d) => d.shown)
        .flatMap((d) =>
          chart.series.map(([name], k) => ({
            class: `${d.color} average`,
            dim: strip.focus != null && strip.focus !== d.name,
            // The second series runs downwards, as both have the color of the device.
            values: averageOf(`${name}:${d.name}`).map((v) =>
              v == null || k === 0 ? v : -v,
            ),
          })),
        );
      const all = split ? parts.map((p) => p.values) : [...average, ...peak];
      const top =
        chart.top?.(sample) ??
        scale(Math.max(0, ...known(all.flat()).map(Math.abs)));
      const time = (i) => new Date((end - (count - 1 - i) * step) * 1000);
      const width = plot.clientWidth;
      const height = plot.clientHeight;
      const { picture, x, y } = axes({
        width,
        height,
        count,
        top,
        bottom: split ? -top : 0,
        time,
        every: every[shown],
        format: chart.format,
        label: `${chart.name} load over time`,
      });
      // An empty plot looks like zero, so the time before the first reading is covered.
      const first = count - 1 - Math.floor((end - history.since) / step);
      if (first > 0) {
        const until = Number(x(Math.min(first, count - 1)));
        picture.append(
          svg("rect", {
            x: LEFT,
            y: ABOVE,
            width: until - LEFT,
            height: height - AXIS - ABOVE + 1,
          }),
        );
        if (until - LEFT > 100) {
          picture.append(
            svg("text", { x: LEFT + 8, y: ABOVE + 17 }, "Not measured"),
          );
        }
      }
      for (const part of parts) {
        const d = lines(part.values, x, y);
        picture.append(
          svg("path", { class: `${part.class}${part.dim ? " dim" : ""}`, d }),
        );
      }
      let base = empty.map(() => 0);
      (split ? [] : average).forEach((values, k) => {
        const line = values.map((v, i) =>
          v == null || base[i] == null ? null : base[i] + v,
        );
        const from = base.map((v, i) => (line[i] == null ? null : v));
        const paths = [["area", band(from, line, x, y)]];
        // Peaks of stacked series need not fall together either.
        if (!chart.stack && known(peak[k]).length)
          paths.push(["peak", band(line, peak[k], x, y)]);
        paths.push(["average", lines(line, x, y)]);
        for (const [name, d] of paths) {
          picture.append(svg("path", { class: `${classes[k]} ${name}`, d }));
        }
        if (chart.stack) base = line;
      });
      const limit = chart.limit?.(sample);
      if (limit && limit < top) {
        const at = Number(y(limit));
        picture.append(
          svg("line", { x1: LEFT, x2: width, y1: at, y2: at, class: "limit" }),
          svg(
            "text",
            { x: width - 2, y: at - 5, "text-anchor": "end" },
            `${chart.series[0][1]} limit ${chart.format(limit)}`,
          ),
        );
      }
      const cursor = svg("g", { class: "cursor" });
      const line = svg("line", { y1: ABOVE, y2: height - AXIS });
      const reading = svg("text", { y: ABOVE - 7 });
      cursor.append(line, reading);
      plot.replaceChildren(picture);

      const when = (d) =>
        shown === "hour" || shown === "six_hours"
          ? clock(d)
          : `${day(d)} ${clock(d)}`;
      const value = (name, at) =>
        at == null ? sample.now[name] : averageOf(name)[at];
      const total = (name, at) =>
        sum((sources(name) ?? [name]).map((name) => value(name, at)));
      const show = (v) => (v == null ? "no data" : chart.format(v));
      chart.series.forEach(([name], k) => {
        values[k].textContent = show(total(name, null));
      });
      // Moving the crosshair changes only the cursor and its readings.
      let previousPoint;
      strip.point = () => {
        const at = hover == null ? null : Math.round(hover * (count - 1));
        if (at === previousPoint) return;
        previousPoint = at;
        if (at == null) cursor.remove();
        else {
          line.setAttribute("x1", x(at));
          line.setAttribute("x2", x(at));
          const left = at < count / 2;
          reading.setAttribute("x", left ? x(at) : Number(x(at)) + 1);
          reading.setAttribute("text-anchor", left ? "start" : "end");
          reading.textContent = [
            when(time(at)),
            ...chart.series.map(
              ([name, title]) => `${title} ${show(total(name, at))}`,
            ),
          ].join(" · ");
          if (!cursor.isConnected) picture.append(cursor);
        }
        if (split) listDevices(strip, devices, at, value);
      };
      if (!split) {
        delete table.dataset.names;
        table.replaceChildren();
      }
      strip.point();
    };
    const drawAll = () => strips.forEach(draw);

    let request = 0;
    const load = async () => {
      const current = ++request;
      const wanted = range;
      let devices = strips.some(isOpen) ? "?devices" : "";
      if (only) devices = `?devices=${only.join()}`;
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
      const inside = area?.width - LEFT - 1;
      hover = area
        ? Math.max(0, Math.min(1, (event.clientX - area.left - LEFT) / inside))
        : null;
      strips.forEach((s) => s.point?.());
    });
    place.addEventListener("pointerleave", () => {
      hover = null;
      strips.forEach((s) => s.point?.());
    });
    const resized = new ResizeObserver(drawAll);
    for (const { plot } of strips) resized.observe(plot);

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
        const stale = observed
          ? ` Values from ${zino.time(new Date(observed))} are stale.`
          : "";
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

  // Values that were missing when the page was made follow once they are read.
  const temperatures = async () => {
    const table = document.querySelector('[data-temperatures="true"]');
    if (!table) return;
    table.dataset.temperatures = "false";
    try {
      const response = await fetch("/api/v1/temperatures", {
        headers: { Accept: "application/json" },
      });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      const { celsius: pools, findings } = await response.json();
      for (const place of document.querySelectorAll("[data-findings]")) {
        const [pool, disk] = place.dataset.findings.split("/");
        // As text: a GUID can be too large for a number.
        place.hidden = !findings[pool]?.includes(disk);
      }
      for (const place of document.querySelectorAll("[data-celsius]")) {
        const [pool, disk] = place.dataset.celsius.split("/");
        const all = Object.values(pools[pool] ?? {});
        const values = disk ? known([pools[pool]?.[disk]]) : all;
        const ends = new Set([Math.min(...values), Math.max(...values)]);
        place.textContent = values.length ? `${[...ends].join(" to ")} °C` : "";
      }
      // The server names these disks and what to do. It knows them by now, so this ends.
      const overview = document.querySelector("[data-smart]");
      const bad = Object.values(findings).flat().length;
      if (bad > Number(overview?.dataset.smart ?? bad)) {
        window.htmx?.trigger(overview, "refresh");
      }
    } catch (error) {
      console.warn("Could not load the temperatures.", error);
    }
  };

  // What a disk recorded itself.
  const record = () => {
    const plot = document.querySelector("[data-record]");
    if (!plot) return;
    const values = plot.dataset.record
      .split(" ")
      .map((v) => (v === "-" ? null : Number(v)));
    const step = Number(plot.dataset.minutes) * 60;
    const span = step * values.length;
    const end = Date.parse(plot.dataset.end);
    const draw = () => {
      if (!plot.clientWidth) return;
      const { picture, x, y } = axes({
        width: plot.clientWidth,
        height: plot.clientHeight,
        count: values.length,
        // Round tens around all values.
        top: Math.ceil((Math.max(...known(values)) + 1) / 10) * 10,
        bottom: Math.floor(Math.min(...known(values)) / 10) * 10,
        time: (i) => new Date(end - (values.length - 1 - i) * step * 1000),
        every: Object.values(every).find((s) => span / s < 9) ?? 30 * 86400,
        format: celsius,
        label: "Temperature over time",
      });
      picture.append(
        svg("path", { class: "first average", d: lines(values, x, y) }),
      );
      plot.replaceChildren(picture);
    };
    const resized = new ResizeObserver(draw);
    resized.observe(plot);
  };

  // The dashboard may arrive with a swap and leave with the next one.
  let current = null;
  const attach = () => {
    temperatures();
    const box = document.querySelector("[data-metrics]");
    if (box === current) return;
    stop?.();
    current = box;
    stop = box && window.EventSource ? start(box) : null;
  };
  document.addEventListener("htmx:afterSwap", attach);
  attach();
  record();
})();
