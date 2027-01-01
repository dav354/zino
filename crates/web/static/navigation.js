// Use the rendered tree for both filtering and path menus.
"use strict";

(() => {
  const workspace = document.getElementById("workspace");
  if (!workspace || !window.htmx) return;
  const make = (tag, text = "") => {
    const el = document.createElement(tag);
    el.textContent = text;
    return el;
  };
  const popup = make("nav");
  popup.id = "destinations";
  popup.className = "popup";
  popup.setAttribute("aria-label", "Resource links");
  popup.hidden = true;
  document.body.append(popup);
  let opener;
  const term = (input) => input.value.trim().toLowerCase();
  const matches = (name, query) => name.toLowerCase().includes(query);
  const close = () => {
    opener?.setAttribute("aria-expanded", "false");
    opener = null;
    popup.hidden = true;
    popup.replaceChildren();
  };
  const place = () => {
    const box = opener.getBoundingClientRect();
    popup.hidden = false;
    popup.style.left = `${Math.max(4, Math.min(box.left, innerWidth - popup.offsetWidth - 4))}px`;
    popup.style.top = `${Math.max(4, Math.min(box.bottom + 3, innerHeight - popup.offsetHeight - 4))}px`;
  };
  const link = ({ name, href }) => {
    const a = make("a", name);
    a.href = href;
    return a;
  };
  const show = (list, items, query) => {
    const rows = items.filter((item) => matches(item.name, query));
    list.replaceChildren(...rows.map(link));
    if (!rows.length) list.append(make("p", "No matches"));
    list.scrollTop = 0;
  };
  const openLevel = (button, rows) => {
    const again = opener === button;
    close();
    if (again) return;
    opener = button;
    button.setAttribute("aria-expanded", "true");
    const list = make("div");
    const items = rows.map((row) => {
      const a = row.querySelector("a");
      return {
        name: a.textContent.trim(),
        href: a.href,
        current: row.querySelector('[aria-current="page"]'),
      };
    });
    const filter = make("input");
    filter.type = "search";
    filter.placeholder = "Filter this level";
    filter.setAttribute("aria-label", filter.placeholder);
    filter.hidden = items.length <= 10;
    filter.oninput = () => show(list, items, term(filter));
    popup.replaceChildren(filter, list);
    show(list, items, "");
    const index = items.findIndex((item) => item.current);
    const selected = list.children[index];
    selected?.setAttribute("aria-current", "true");
    place();
    selected?.scrollIntoView({ block: "nearest" });
    (filter.hidden ? (selected ?? list.firstChild) : filter).focus({
      preventScroll: true,
    });
  };
  const setup = () => {
    close();
    const tree = document.getElementById("tree");
    if (!tree) return;
    const filter = document.getElementById("tree-filter");
    filter.hidden = false;
    const input = filter.querySelector("input");
    const count = filter.querySelector("output");
    const branches = [...tree.querySelectorAll("li.branch")];
    let previous;
    function apply() {
      const query = term(input);
      if (query && previous === undefined) previous = tree.scrollTop;
      tree.classList.toggle("filtering", !!query);
      const hits = new Set();
      const shown = new Set();
      for (const row of branches) {
        if (!query || !matches(row.dataset.name, query)) continue;
        hits.add(row);
        for (
          let parent = row;
          parent && !shown.has(parent);
          parent = parent.parentElement.closest("li.branch")
        )
          shown.add(parent);
      }
      for (const row of branches) row.hidden = !!query && !shown.has(row);
      count.textContent = !query
        ? ""
        : hits.size
          ? `${hits.size} ${hits.size === 1 ? "match" : "matches"}`
          : "No matches";
      if (query) tree.scrollTop = 0;
      else if (previous !== undefined) {
        tree.scrollTop = previous;
        previous = undefined;
      }
    }
    input.value = "";
    input.oninput = apply;
    input.onkeydown = (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        input.value = "";
        apply();
      }
    };
    for (const old of workspace.querySelectorAll(".path button")) old.remove();
    for (const a of workspace.querySelectorAll(".path li > a")) {
      const pool = a.pathname.startsWith("/pools/");
      const path = decodeURIComponent(a.pathname.slice("/datasets/".length));
      const parent = branches.find((row) => row.dataset.name === path);
      const rows = pool
        ? [...tree.querySelectorAll(":scope > ul > li")]
        : [...(parent?.querySelectorAll(":scope > ul > li") ?? [])];
      if (!rows.length) continue;
      const button = make("button", "⌄");
      button.type = "button";
      button.setAttribute(
        "aria-label",
        pool ? "Browse pools" : `Browse children of ${path}`,
      );
      button.setAttribute("aria-controls", popup.id);
      button.setAttribute("aria-expanded", "false");
      button.onclick = () => openLevel(button, rows);
      a.after(button);
    }
  };
  document.addEventListener("keydown", (e) => {
    if (
      e.ctrlKey ||
      e.altKey ||
      e.metaKey ||
      document.querySelector("dialog[open]")
    )
      return;
    if (!opener) return;
    const anchors = [...popup.querySelectorAll("a")];
    const at = anchors.indexOf(e.target);
    if (e.key === "Escape") {
      const from = opener;
      close();
      from.focus();
    } else if (e.key === "Enter" && e.target.matches("input"))
      popup.querySelector("a")?.click();
    else if (e.key === "ArrowDown") (anchors[at + 1] ?? anchors[0])?.focus();
    else if (e.key === "ArrowUp") (anchors[at - 1] ?? anchors.at(-1))?.focus();
    else return;
    e.preventDefault();
  });
  const outside = (e) => {
    if (opener && e.target !== opener && !popup.contains(e.target)) close();
  };
  document.addEventListener("pointerdown", outside);
  document.addEventListener("focusin", outside);
  popup.addEventListener("click", (e) => {
    if (e.target.closest("a")) close();
  });
  window.addEventListener("resize", close);
  window.addEventListener("pagehide", close);
  document.body.addEventListener("htmx:afterSwap", (e) => {
    if (e.detail.target === workspace) setup();
  });
  document.body.addEventListener("htmx:historyRestore", setup);
  setup();
})();
