// Dialogs, the tree and pane sizes. Every link and form also works without this script.
"use strict";

(() => {
  const workspace = document.getElementById("workspace");
  const dialog = document.getElementById("dialog");
  const body = document.getElementById("dialog-body");
  if (!workspace || !window.htmx || !dialog.showModal) return;

  // What the tab remembers about the tree.
  const key = "zfsui.tree";
  const state = { closed: [], scroll: 0, width: null, selected: null };
  try {
    const saved = JSON.parse(sessionStorage.getItem(key));
    if (Array.isArray(saved?.closed)) {
      state.closed = saved.closed.filter((name) => typeof name === "string");
    }
    if (Number.isFinite(saved?.scroll)) state.scroll = saved.scroll;
    if (Number.isFinite(saved?.width)) state.width = saved.width;
    if (typeof saved?.selected === "string") state.selected = saved.selected;
  } catch {
    console.warn("Cannot restore the tree layout.");
  }
  const save = () => {
    try {
      sessionStorage.setItem(key, JSON.stringify(state));
    } catch {
      console.warn("Cannot save the tree layout in this tab.");
    }
  };
  const tree = () => document.getElementById("tree");
  const handle = () => document.getElementById("tree-resize");

  const setWidth = (requested) => {
    const max = Math.max(160, Math.floor(window.innerWidth / 2));
    const width = Math.max(160, Math.min(Math.round(requested), max));
    workspace.style.setProperty("--tree", `${width}px`);
    const bar = handle();
    bar.setAttribute("aria-valuemin", 160);
    bar.setAttribute("aria-valuemax", max);
    bar.setAttribute("aria-valuenow", width);
    bar.setAttribute("aria-valuetext", `${width} pixels`);
    return width;
  };

  // The tree is new markup after each navigation; give it back its state.
  const restore = () => {
    const nav = tree();
    if (!nav) return;
    for (const node of nav.querySelectorAll("[data-branch]")) {
      node.open = !state.closed.includes(node.dataset.branch);
    }
    const current = nav.querySelector('ul [aria-current="page"]');
    const selected = current?.getAttribute("href") ?? null;
    if (selected !== state.selected) {
      // A new selection must be visible, however it was reached.
      let list = current?.closest("li")?.parentElement.closest("li");
      while (list) {
        list.querySelector("[data-branch]").open = true;
        list = list.parentElement.closest("li");
      }
      state.selected = selected;
    }
    nav.scrollTop = state.scroll;
    if (current && matchMedia("(min-width: 48.01rem)").matches) {
      current.closest(".node").scrollIntoView({ block: "nearest" });
    }
    handle().hidden = false;
    setWidth(state.width ?? nav.offsetWidth);
    save();
  };
  // `toggle` does not bubble, and restoring fires it too, which changes nothing.
  workspace.addEventListener(
    "toggle",
    (event) => {
      const name = event.target.dataset?.branch;
      if (!name) return;
      state.closed = state.closed.filter((other) => other !== name);
      if (!event.target.open) state.closed.push(name);
      save();
    },
    true,
  );
  workspace.addEventListener(
    "scroll",
    (event) => {
      if (event.target.id === "tree") state.scroll = event.target.scrollTop;
    },
    true,
  );
  window.addEventListener("pagehide", save);

  workspace.addEventListener("pointerdown", (event) => {
    if (event.target.id !== "tree-resize" || event.button !== 0) return;
    event.target.setPointerCapture(event.pointerId);
  });
  workspace.addEventListener("pointermove", (event) => {
    if (
      event.target.id !== "tree-resize" ||
      !event.target.hasPointerCapture(event.pointerId)
    )
      return;
    const left = workspace.getBoundingClientRect().left;
    state.width = setWidth(event.clientX - left);
  });
  workspace.addEventListener("lostpointercapture", save);
  workspace.addEventListener("keydown", (event) => {
    if (event.target.id !== "tree-resize") return;
    const step = { ArrowLeft: -16, ArrowRight: 16 }[event.key];
    if (!step) return;
    event.preventDefault();
    state.width = setWidth(tree().offsetWidth + step);
    save();
  });
  window.addEventListener("resize", () => {
    if (state.width) setWidth(state.width);
  });

  // An action's link names its form, which may only arrive with the swap.
  const focusForm = () => {
    const id = decodeURIComponent(location.hash.slice(1));
    const form = id ? document.getElementById(id) : null;
    if (!form?.classList.contains("action-form")) return;
    form.scrollIntoView({ block: "center" });
    form
      .querySelector("input:not([type=hidden]), select, button")
      ?.focus({ preventScroll: true });
  };

  // Set once Apply was sent: the page behind the dialog may be out of date.
  let applied = false;
  const say = (text) => {
    const alert = document.createElement("p");
    alert.setAttribute("role", "alert");
    alert.textContent = text;
    body.prepend(alert);
  };
  document.body.addEventListener("htmx:beforeRequest", (event) => {
    if (event.detail.requestConfig.path === "/changes/apply") applied = true;
  });
  document.body.addEventListener("htmx:afterSwap", (event) => {
    if (event.detail.target === workspace) {
      restore();
      focusForm();
    } else if (event.detail.target === body) {
      if (!dialog.open) dialog.showModal();
      dialog.scrollTo(0, 0);
      const heading = body.querySelector("h1");
      if (heading) dialog.setAttribute("aria-label", heading.textContent);
      // A review starts at its text, so Enter never applies it by accident.
      const first = body.querySelector("[autofocus], [role=alert]") ?? heading;
      if (first && !first.matches("input")) first.tabIndex = -1;
      first?.focus();
    }
  });
  document.body.addEventListener("htmx:historyRestore", restore);
  // The session may have ended: load the page as a whole and let it redirect.
  document.body.addEventListener("htmx:historyCacheMissLoadError", () =>
    location.reload(),
  );
  document.body.addEventListener("htmx:sendError", (event) => {
    const { elt, requestConfig } = event.detail;
    if (dialog.open) {
      say(
        requestConfig.path === "/changes/apply"
          ? "Cannot reach the server. The outcome is unknown. Check the dataset before trying again."
          : "Cannot reach the server. Nothing ran.",
      );
    } else if (elt.href) location.assign(elt.href);
  });

  // Captured, so that HTMX does not also follow the link.
  body.addEventListener(
    "click",
    (event) => {
      if (!event.target.closest("[data-close]")) return;
      event.preventDefault();
      event.stopPropagation();
      dialog.close();
    },
    true,
  );
  // The browser returns focus to the opener; HTMX keeps it there by ID after the swap.
  dialog.addEventListener("close", () => {
    // A passphrase or an old plan must not stay in the page.
    body.replaceChildren();
    if (!applied) return;
    applied = false;
    htmx.ajax("GET", location.pathname + location.search, {
      target: "#workspace",
      swap: "innerHTML",
    });
  });

  restore();
  focusForm();
})();
