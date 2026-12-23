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
};
