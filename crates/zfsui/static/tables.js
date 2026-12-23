// Sort tables by a column. The server's order returns with the third click.
"use strict";

(() => {
  const chosen = new Map();
  const units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];

  // A cell compares by its exact value where it has one, else by its text.
  const value = (cell) => {
    const holder = cell?.matches("[data-bytes], [data-sort]")
      ? cell
      : cell?.querySelector("[data-bytes], [data-sort]");
    if (holder) return Number(holder.dataset.sort ?? holder.dataset.bytes);
    const text = cell?.textContent.trim() ?? "";
    const size = /^(\d+(?:\.\d+)?) ?([KMGTPE]?i?B)?(?:\/s)?$/.exec(text);
    if (!size) return text;
    return Number(size[1]) * 1024 ** Math.max(0, units.indexOf(size[2] ?? "B"));
  };
  const compare = (a, b) =>
    typeof a === "number" && typeof b === "number"
      ? a - b
      : String(a).localeCompare(String(b), "en", { numeric: true });

  const name = (table) =>
    `${location.pathname} ${table.dataset.section ?? table.parentElement.id}`;

  const sort = (table) => {
    const order = chosen.get(name(table));
    const body = table.tBodies[0];
    const rows = [...body.rows];
    for (const [i, row] of rows.entries()) row.dataset.order ??= i;
    for (const [i, th] of [...table.tHead.rows[0].cells].entries()) {
      if (order?.column === i) {
        th.ariaSort = order.down ? "descending" : "ascending";
      } else th.removeAttribute("aria-sort");
    }
    rows.sort((a, b) => {
      const first = a.dataset.order - b.dataset.order;
      if (!order) return first;
      const by = compare(
        value(a.cells[order.column]),
        value(b.cells[order.column]),
      );
      return (order.down ? -by : by) || first;
    });
    body.append(...rows);
  };

  const enhance = (root) => {
    for (const table of root.querySelectorAll("table[data-sortable]")) {
      for (const th of table.tHead.rows[0].cells) {
        if (th.querySelector("button") || !th.textContent.trim()) continue;
        const button = document.createElement("button");
        button.type = "button";
        button.append(...th.childNodes);
        th.append(button);
      }
      if (chosen.has(name(table))) sort(table);
    }
  };

  document.addEventListener("click", (event) => {
    const th = event.target.closest("table[data-sortable] th");
    if (!th || !event.target.closest("button")) return;
    const table = th.closest("table");
    const column = th.cellIndex;
    const first = th.classList.contains("num");
    const order = chosen.get(name(table));
    if (order?.column !== column) {
      chosen.set(name(table), { column, down: first });
    } else if (order.down === first) {
      chosen.set(name(table), { column, down: !first });
    } else chosen.delete(name(table));
    sort(table);
  });
  document.addEventListener("htmx:afterSwap", () => enhance(document));
  enhance(document);
  window.zfsuiSort = enhance;
})();
