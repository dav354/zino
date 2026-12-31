// Units and times as every page shows them.
"use strict";

const units = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];

window.zino = {
  units: ["B", ...units],
  // Same rules as the server: binary units with one decimal.
  iec(bytes) {
    if (bytes < 1024) return `${Math.round(bytes)} B`;
    let value = bytes / 1024;
    let unit = 0;
    while (value >= 1024 && unit < units.length - 1) {
      value /= 1024;
      unit += 1;
    }
    return `${value.toFixed(1)} ${units[unit]}`;
  },
  // Short, in the clock and time zone of the browser: today only the time.
  time(date, seconds = true) {
    const pad = (n) => String(n).padStart(2, "0");
    const clock = `${pad(date.getHours())}:${pad(date.getMinutes())}`;
    const now = new Date();
    if (date.toDateString() === now.toDateString())
      return seconds ? `${clock}:${pad(date.getSeconds())}` : clock;
    const day = date.toLocaleDateString("en-GB", {
      day: "numeric",
      month: "short",
      year: date.getFullYear() === now.getFullYear() ? undefined : "numeric",
    });
    return `${day} ${clock}`;
  },
  // The exact time stays in the tooltip.
  localTimes(root = document) {
    for (const time of root.querySelectorAll("time[datetime]"))
      time.textContent = zino.time(new Date(time.dateTime));
  },
};
zino.localTimes();
for (const name of ["htmx:afterSwap", "htmx:historyRestore"])
  document.addEventListener(name, () => zino.localTimes());
