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

  // The context menu repeats what the pages offer, plus folding whole subtrees.
  const menu = document.getElementById("context-menu");
  const fold = (root, open) => {
    for (const node of root.querySelectorAll("[data-branch]")) node.open = open;
  };
  const entries = (target) => {
    const nav = tree();
    const row = target.closest("li.branch");
    if (!row) {
      return [
        ["Expand all", () => fold(nav, true)],
        ["Collapse all", () => fold(nav, false)],
      ];
    }
    const link = row.querySelector("a");
    const items = [
      ["Open", () => link.click()],
      [
        "Copy name",
        async () => {
          try {
            await navigator.clipboard.writeText(row.dataset.name);
          } catch {
            // Refused or missing: offer the name for copying by hand.
            window.prompt("Copy the name:", row.dataset.name);
          }
        },
      ],
    ];
    if (row.querySelector("[data-branch]")) {
      items.push(
        null,
        ["Expand all below", () => fold(row, true)],
        ["Collapse all below", () => fold(row, false)],
      );
    }
    return items;
  };
  const closeMenu = () => {
    menu.hidden = true;
  };
  workspace.addEventListener("contextmenu", (event) => {
    if (!event.target.closest("#tree")) return;
    event.preventDefault();
    const opener = document.activeElement;
    menu.replaceChildren(
      ...entries(event.target).map((entry) => {
        if (!entry) return document.createElement("hr");
        const button = document.createElement("button");
        button.type = "button";
        button.role = "menuitem";
        button.textContent = entry[0];
        button.addEventListener("click", () => {
          closeMenu();
          opener?.focus({ preventScroll: true });
          entry[1]();
        });
        return button;
      }),
    );
    menu.hidden = false;
    // The menu key reports no pointer position in some browsers.
    const box = event.target.getBoundingClientRect();
    const x = event.clientX || box.left + 16;
    const y = event.clientY || box.bottom;
    menu.style.left = `${Math.min(x, innerWidth - menu.offsetWidth - 4)}px`;
    menu.style.top = `${Math.min(y, innerHeight - menu.offsetHeight - 4)}px`;
    menu.querySelector("button").focus({ preventScroll: true });
    menu.onkeydown = (key) => {
      const items = [...menu.querySelectorAll("button")];
      const step = { ArrowDown: 1, ArrowUp: -1 }[key.key];
      if (step) {
        key.preventDefault();
        const at = items.indexOf(document.activeElement);
        items[(at + step + items.length) % items.length].focus();
      } else if (key.key === "Escape" || key.key === "Tab") {
        key.preventDefault();
        closeMenu();
        opener?.focus({ preventScroll: true });
      }
    };
  });
  document.addEventListener("pointerdown", (event) => {
    if (!menu.contains(event.target)) closeMenu();
    for (const open of document.querySelectorAll("details.menu[open]")) {
      if (!open.contains(event.target)) open.open = false;
    }
  });
  // Left folds the selected entry, Right unfolds it.
  workspace.addEventListener("keydown", (event) => {
    const node = event.target.closest?.(".node a")?.closest(".node");
    const branch = node?.querySelector("[data-branch]");
    if (!branch || !["ArrowLeft", "ArrowRight"].includes(event.key)) return;
    event.preventDefault();
    branch.open = event.key === "ArrowRight";
  });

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

  // Show what the property form would run, before the review checks it.
  const quote = (value) =>
    /^[\w.%+-]+$/.test(value) ? value : `'${value.replaceAll("'", "'\\''")}'`;
  const showCommand = (form) => {
    const line = form.querySelector("[data-live-command]");
    if (!line) return;
    const fill = (template, value) =>
      template.replace("{}", () => quote(value));
    const commands = [];
    const way = form.querySelector("[name=action]:checked");
    const value = form.elements.value?.value.trim() ?? "";
    if (way && (way.value !== "set" || value)) {
      commands.push(fill(way.dataset.command, value));
    }
    for (const field of form.querySelectorAll("[data-set]")) {
      const chosen = field.value.trim();
      if (!field.dataset.set || !chosen) continue;
      commands.push(
        chosen === "inherit"
          ? field.dataset.inherit
          : fill(field.dataset.set, chosen),
      );
    }
    const existing = form.elements.existing;
    if (existing?.checked) {
      // Without a command of its own, only the review can show what runs instead.
      if (existing.dataset.command) commands.push(existing.dataset.command);
      else commands.length = 0;
    }
    line.textContent = commands.join("\n");
    line.hidden = !commands.length;
  };
  const showCommands = () => {
    for (const form of document.querySelectorAll('[data-form="property"]')) {
      showCommand(form);
    }
  };
  document.addEventListener("input", (event) => {
    const form = event.target.closest?.('[data-form="property"]');
    if (!form) return;
    // Choosing a value means setting it.
    if (event.target.name === "value") form.elements.action.value = "set";
    showCommand(form);
  });

  // The server takes a value beside another choice for a mistake.
  document.addEventListener("formdata", (event) => {
    if (!event.target.matches('[data-form="property"]')) return;
    if (event.formData.get("action") !== "set") event.formData.delete("value");
  });

  // Set once Apply was sent: the page behind the dialog may be out of date.
  let applied = false;
  // The request whose answer belongs into the dialog.
  let pending = null;
  const applies = ["/changes/apply", "/maintenance/apply"];
  const applying = () => applies.includes(pending?.path);
  const say = (text) => {
    const alert = document.createElement("p");
    alert.setAttribute("role", "alert");
    alert.textContent = text;
    body.prepend(alert);
  };
  document.body.addEventListener("htmx:beforeRequest", (event) => {
    const { target, xhr, requestConfig } = event.detail;
    if (target !== body) return;
    pending = { xhr, path: requestConfig.path };
    if (applying()) applied = true;
  });
  document.body.addEventListener("htmx:afterRequest", (event) => {
    if (event.detail.xhr === pending?.xhr) pending = null;
  });
  document.body.addEventListener("htmx:afterSwap", (event) => {
    if (event.detail.target === workspace) {
      restore();
    } else if (event.detail.target === body) {
      if (!dialog.open) dialog.showModal();
      dialog.scrollTo(0, 0);
      showCommands();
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
    const apply = applies.includes(requestConfig.path);
    if (dialog.open || apply) {
      if (!dialog.open) dialog.showModal();
      say(
        apply
          ? "Cannot reach the server. The outcome is unknown. Check the current state before trying again."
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
    if (applying()) {
      // Apply cannot be taken back; its answer opens the dialog again.
      for (const input of body.querySelectorAll("[type=password]")) {
        input.value = "";
      }
      return;
    }
    pending?.xhr.abort();
    pending = null;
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
  showCommands();
})();
