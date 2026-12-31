// Sort tables by a column; the server's order returns with the third click. Fold groups of rows,
// and search in tables.
"use strict";

(() => {
  const chosen = new Map();

  // A cell compares by its exact value where it has one, else by its text.
  const value = (cell) => {
    const holder = cell?.matches("[data-bytes], [data-sort]")
      ? cell
      : cell?.querySelector("[data-bytes], [data-sort]");
    const time = cell?.querySelector("time[datetime]");
    if (time) return Date.parse(time.dateTime);
    if (holder) return Number(holder.dataset.sort ?? holder.dataset.bytes);
    const text = cell?.textContent.trim() ?? "";
    const size = /^(\d+(?:\.\d+)?) ?([KMGTPE]?i?B)?(?:\/s)?$/.exec(text);
    if (!size) return text;
    return (
      Number(size[1]) * 1024 ** Math.max(0, zino.units.indexOf(size[2] ?? "B"))
    );
  };
  const { compare: collate } = new Intl.Collator("en", { numeric: true });
  const compare = (a, b) =>
    typeof a === "number" && typeof b === "number"
      ? a - b
      : collate(String(a), String(b));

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
    rows.sort((a, b) => a.dataset.order - b.dataset.order);
    // Thousands of snapshots compare often, so each cell is read once.
    const values = new Map(
      order && rows.map((row) => [row, value(row.cells[order.column])]),
    );
    const by = ([a], [b]) => {
      const result = compare(values.get(a), values.get(b));
      return order.down ? -result : result;
    };
    body.append(...(order ? arrange(rows, by) : rows));
  };
  // Rows below another one, such as the disks of a mirror, stay with it.
  const depth = (row) => Number(row.cells[0].dataset.depth ?? 0);
  const arrange = (rows, by) => {
    const families = [];
    for (const row of rows) {
      if (families.length && depth(row) > depth(rows[0]))
        families.at(-1).push(row);
      else families.push([row]);
    }
    families.sort(by);
    return families.flatMap(([row, ...below]) => [row, ...arrange(below, by)]);
  };

  // Which groups were folded or opened by hand in this tab.
  let folds = {};
  try {
    folds = JSON.parse(sessionStorage.getItem("zino.folds")) ?? {};
  } catch {
    // Invalid or blocked tab storage: every group starts as the server says.
  }
  const fold = (button) => {
    const row = button.closest("tr");
    let below = row.nextElementSibling;
    while (below && depth(below) > depth(row)) {
      below.hidden = button.ariaExpanded !== "true";
      below = below.nextElementSibling;
    }
  };
  const group = (button) =>
    `${location.pathname} ${button.closest("tr").dataset.vdev}`;

  const enhance = (root) => {
    for (const table of root.querySelectorAll("table[data-sortable]")) {
      for (const th of table.tHead.rows[0].cells) {
        if (th.matches("[data-unsorted]") || th.querySelector("button"))
          continue;
        if (!th.textContent.trim()) continue;
        const button = document.createElement("button");
        button.type = "button";
        button.append(...th.childNodes);
        th.append(button);
      }
      if (chosen.has(name(table))) sort(table);
      // Without this script every group stays open, so only it makes the buttons.
      for (const mark of table.querySelectorAll("span[data-fold]")) {
        const button = document.createElement("button");
        button.type = "button";
        button.className = "disclose";
        button.append(...mark.childNodes);
        mark.replaceWith(button);
        button.ariaExpanded = String(folds[group(button)] ?? mark.dataset.fold);
        fold(button);
      }
    }
  };

  document.addEventListener("click", (event) => {
    const button = event.target.closest("td .disclose");
    if (!button) return;
    folds[group(button)] = button.ariaExpanded !== "true";
    button.ariaExpanded = String(folds[group(button)]);
    fold(button);
    try {
      sessionStorage.setItem("zino.folds", JSON.stringify(folds));
    } catch {
      // The choice then ends with the page.
    }
  });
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
  // The rows that hold every word, as the server finds them without this script.
  const search = (field) => {
    const words = field.value.toLowerCase().split(/\s+/);
    const tables = `table[data-searched="${field.dataset.search}"] > tbody > tr`;
    const rows = document.querySelectorAll(tables);
    let found = 0;
    for (const row of rows) {
      const cells = row.querySelectorAll("td:not(.actions)");
      const texts = [...cells].map((cell) => cell.textContent.toLowerCase());
      const text = texts.join(" ");
      const all = words.every((word) => text.includes(word));
      row.dataset.found = all;
      found += all;
    }
    field.form.querySelector("output").value = `${found} of ${rows.length}`;
  };
  document.addEventListener("input", (event) => {
    if (event.target.matches("[data-search]")) search(event.target);
  });

  document.addEventListener("htmx:afterSwap", () => enhance(document));
  enhance(document);
  window.zinoSort = enhance;
})();
