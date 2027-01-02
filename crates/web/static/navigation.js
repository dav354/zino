// Search and path menus only navigate. The server still decides what each page offers.
"use strict";

(() => {
  const workspace = document.getElementById("workspace");
  const search = document.getElementById("find-resource");
  if (!workspace || !search || !window.htmx) return;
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
  search.after(popup);
  search.setAttribute("aria-controls", popup.id);
  search.hidden = false;
  let opener, controller, destinations, listings;
  const term = (input) => input.value.trim().toLowerCase();
  const matches = (name, query) => name.toLowerCase().includes(query);
  const close = () => {
    controller?.abort();
    controller = null;
    if (opener && opener !== search)
      opener.setAttribute("aria-expanded", "false");
    opener = null;
    search.value = "";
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
  const listingRows = (page, path) =>
    [...page.querySelectorAll("main [data-find]")].map((row) => ({
      name: row.dataset.find,
      href: row.id
        ? `${path}#${encodeURIComponent(row.id)}`
        : (row.querySelector("a[data-resource]")?.getAttribute("href") ?? path),
    }));
  const results = make("div");
  const include = make("button");
  const message = make("p");
  message.setAttribute("role", "status");
  const find = () => {
    const query = term(search);
    show(
      results,
      query ? destinations : destinations.filter((item) => item.top),
      query,
    );
    place();
  };
  // Read only the listings offered in this workspace, once per explicit request.
  include.onclick = async () => {
    const request = new AbortController();
    controller = request;
    include.hidden = true;
    search.focus();
    message.hidden = false;
    message.textContent = "Reading listings…";
    const failed = [];
    const extra = await Promise.all(
      listings.map(async ({ href, name }) => {
        try {
          const response = await fetch(href, {
            headers: { "HX-Request": "true", "HX-Target": "workspace" },
            redirect: "error",
            signal: request.signal,
          });
          if (!response.ok) throw new Error("Listing unavailable");
          const page = new DOMParser().parseFromString(
            await response.text(),
            "text/html",
          );
          if (
            !page.querySelector("main") ||
            page.querySelector("main [role=alert]")
          )
            failed.push(name);
          return listingRows(page, href);
        } catch {
          failed.push(name);
          return [];
        }
      }),
    );
    if (request.signal.aborted) return;
    destinations.push(...extra.flat());
    message.hidden = !failed.length;
    message.textContent = failed.length
      ? `Incomplete listings: ${failed.join(", ")}`
      : "";
    find();
  };
  const openSearch = () => {
    if (opener === search) return;
    close();
    opener = search;
    const pages = [
      ...workspace.querySelectorAll("#tree > a, #host-pages a"),
    ].map((a) => ({
      name: a.textContent.trim(),
      href: a.getAttribute("href"),
      top: true,
    }));
    listings = pages.filter(
      (item) =>
        ["/shares", "/accounts", "/schedules"].includes(item.href) &&
        item.href !== location.pathname,
    );
    destinations = [...pages];
    for (const row of workspace.querySelectorAll("#tree .branch")) {
      const a = row.querySelector("a");
      destinations.push({
        name: row.dataset.name,
        href: a.href,
        top: !row.dataset.name.includes("/"),
      });
    }
    for (const a of document
      .getElementById("disk-links")
      .content.querySelectorAll("a"))
      destinations.push({
        name: `Disk · ${a.textContent}`,
        href: a.getAttribute("href"),
      });
    for (const a of workspace.querySelectorAll('main a[id^="snapshot:"]'))
      destinations.push({ name: a.title, href: a.href });
    if (["/shares", "/accounts", "/schedules"].includes(location.pathname))
      destinations.push(...listingRows(document, location.pathname));
    include.hidden = !listings.length;
    include.textContent = `Also search: ${listings.map((item) => item.name).join(", ")}`;
    message.hidden = true;
    popup.replaceChildren(results, include, message);
    find();
  };
  search.onfocus = openSearch;
  search.onclick = openSearch;
  search.oninput = () => {
    openSearch();
    find();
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
    if (
      e.key === "/" &&
      !e.target.closest("input, textarea, select, [contenteditable]")
    ) {
      e.preventDefault();
      search.focus();
      openSearch();
      search.select();
      return;
    }
    if (!opener) return;
    const anchors = [...popup.querySelectorAll("a, button:not([hidden])")];
    const at = anchors.indexOf(e.target);
    if (e.key === "Escape") {
      const from = opener;
      close();
      if (from === search) search.blur();
      else from.focus();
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
