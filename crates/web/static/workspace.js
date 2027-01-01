// Dialogs, the tree and pane sizes. Every link and form also works without this script.
"use strict";

(() => {
  const workspace = document.getElementById("workspace");
  const dialog = document.getElementById("dialog");
  const body = document.getElementById("dialog-body");
  if (!workspace || !window.htmx || !dialog.showModal) return;

  // What the tab remembers about the tree.
  const key = "zino.tree";
  const state = {
    closed: [],
    scroll: 0,
    width: null,
    selected: null,
    hidden: false,
  };
  try {
    const saved = JSON.parse(sessionStorage.getItem(key));
    if (Array.isArray(saved?.closed)) {
      state.closed = saved.closed.filter((name) => typeof name === "string");
    }
    if (Number.isFinite(saved?.scroll)) state.scroll = saved.scroll;
    if (Number.isFinite(saved?.width)) state.width = saved.width;
    state.hidden = saved?.hidden === true;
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

  const toggle = document.getElementById("tree-toggle");
  const compact = matchMedia("(max-width: 48rem), (max-height: 30rem)");
  const visibility = () => {
    const hidden = state.hidden && !compact.matches;
    workspace.classList.toggle("tree-hidden", hidden);
    toggle.hidden = compact.matches;
    toggle.title = hidden ? "Show storage tree" : "Hide storage tree";
    toggle.setAttribute("aria-label", toggle.title);
    toggle.setAttribute("aria-expanded", String(!hidden));
    document.getElementById("skip-foot").hidden = hidden;
    if (!hidden && !compact.matches) {
      tree().scrollTop = state.scroll;
      tree()
        .querySelector('ul [aria-current="page"]')
        ?.closest(".node")
        .scrollIntoView({ block: "nearest" });
    }
  };
  toggle.onclick = () => {
    state.hidden = !state.hidden;
    visibility();
    save();
  };
  compact.addEventListener("change", visibility);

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
    handle().hidden = false;
    if (state.width || (!compact.matches && nav.offsetWidth))
      setWidth(state.width ?? nav.offsetWidth);
    visibility();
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
      if (
        event.target.id === "tree" &&
        !event.target.classList.contains("filtering") &&
        !state.hidden
      )
        state.scroll = event.target.scrollTop;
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
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    for (const open of document.querySelectorAll("details.menu[open]")) {
      const inside = open.contains(document.activeElement);
      open.open = false;
      if (inside) open.querySelector("summary").focus();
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

  // The same name as the server gives a restored file without one.
  const restored = (path, date) => {
    const name = path.split("/").pop();
    const dot = name.lastIndexOf(".");
    const [stem, end] =
      dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
    return name && `${stem} (${date || "restored"})${end}`;
  };
  const propose = (target) => {
    const { path, name } = target.form.elements;
    if (target === name) name.dataset.typed = name.value;
    // A name typed by hand stays, also in a form that came back with a refusal.
    const first = restored(path.defaultValue, name.dataset.date);
    const own = name.defaultValue === first ? "" : name.defaultValue;
    if (target !== path || (name.dataset.typed ?? own)) return;
    name.value = restored(path.value, name.dataset.date);
  };
  document.addEventListener("input", (event) => {
    if (event.target.matches('[data-form="restore"] *')) propose(event.target);
    const form = event.target.closest?.('[data-form="property"]');
    // Choosing a value means setting it.
    if (form && event.target.name === "value")
      form.elements.action.value = "set";
  });

  // A choice that is a whole form counts at once.
  document.addEventListener("change", (event) => {
    event.target.closest?.("form[data-instant]")?.requestSubmit();
  });

  // A preset fills the text that counts; other text is a custom one.
  document.addEventListener("change", (event) => {
    const list = event.target;
    if (!list.matches?.("[data-prefill]") || !list.value) return;
    const field = list.form.elements[list.dataset.prefill];
    field.value = list.value;
    field.dispatchEvent(new Event("input", { bubbles: true }));
  });
  document.addEventListener("input", (event) => {
    const { form, name, value } = event.target;
    const list = name && form?.querySelector(`[data-prefill="${name}"]`);
    if (!list) return;
    const known = [...list.options].some((option) => option.value === value);
    list.value = known ? value : "";
  });

  // The server takes a value beside another choice for a mistake.
  document.addEventListener("formdata", (event) => {
    if (!event.target.matches('[data-form="property"]')) return;
    if (event.formData.get("action") !== "set") event.formData.delete("value");
  });

  // A value of a table turns into its field and back. The field lies over the value, so nothing
  // moves. Its server side is view/setting.rs.
  const editor = (value) => document.getElementById(`${value.id}-edit`);
  const enter = (value) => {
    const { activeElement } = document;
    const lost = [null, document.body].includes(activeElement);
    const own =
      value.contains(activeElement) || activeElement === editor(value);
    if (!lost && !own) return;
    const field = value.querySelector('.field [name="value"]');
    (field ?? editor(value))?.focus({ preventScroll: true });
    field?.select?.();
  };
  const unchanged = (form) => {
    const field = form.elements.value;
    if (field.getAttribute("aria-invalid") === "true") return false;
    if (field.options)
      return [...field.options].every((o) => o.selected === o.defaultSelected);
    if (field.type === "checkbox")
      return field.checked === field.defaultChecked;
    return field.value === field.defaultValue;
  };
  workspace.addEventListener("keydown", (event) => {
    const form = event.target.closest(".value .field");
    if (!form) return;
    if (event.key === "Escape") {
      const edit = editor(form.parentElement);
      form.remove();
      edit.focus({ preventScroll: true });
    } else if (event.key === "Enter" && event.target.matches("select")) {
      event.preventDefault();
      form.requestSubmit();
    }
  });
  // A double click on a row does the same as its button, but inside a field it selects a word.
  workspace.addEventListener("dblclick", (event) => {
    const row = event.target.closest("tr");
    const edit = row?.querySelector("[data-edit]");
    if (!edit || row.querySelector(".field")) return;
    if (event.target.closest("a, button, input")) return;
    getSelection().removeAllRanges();
    // The clicks took the focus elsewhere, and it returns here in the end.
    edit.focus({ preventScroll: true });
    edit.click();
  });
  // Its text and its buttons do not take the focus from the field.
  workspace.addEventListener("mousedown", (event) => {
    if (event.target.closest(".value .field > div")) event.preventDefault();
  });
  workspace.addEventListener("focusout", (event) => {
    const form = event.target.closest(".value .field");
    if (!form) return;
    // The next element has the focus only after this event.
    setTimeout(() => {
      if (form.contains(document.activeElement)) return;
      if (form.classList.contains("htmx-request")) return;
      if (unchanged(form)) form.remove();
    });
  });

  // Set once Apply was sent: the page behind the dialog may be out of date.
  let applied = false;
  // The request whose answer belongs into the dialog.
  let pending = null;
  // What opened the dialog, by its ID, and the menu around it, which is closed by then.
  let opener = null;
  const refocus = () => {
    const lost = [null, document.body].includes(document.activeElement);
    if (!opener || !lost) return;
    const menu = opener.menu && document.getElementById(opener.menu);
    const target =
      menu?.querySelector("summary") ||
      (opener.id && document.getElementById(opener.id)) ||
      document.getElementById("main");
    target.focus({ preventScroll: true });
  };
  // These change what the page shows without an Apply: the draft or a running job.
  const direct = [
    "/shares/discard",
    "/shares/forget",
    "/shares/export",
    "/shares/remove",
    "/shares/smb",
    "/shares/smb/remove",
    "/jobs/stop",
  ];
  const changes = (path) => path.endsWith("/apply") || direct.includes(path);
  const say = (text) => {
    if (!dialog.open) dialog.showModal();
    const alert = document.createElement("p");
    alert.setAttribute("role", "alert");
    alert.textContent = text;
    if (!body.hasChildNodes()) {
      const close = document.createElement("button");
      close.type = "button";
      close.dataset.close = "";
      close.textContent = "Close";
      body.append(close);
    }
    body.prepend(alert);
  };
  // The pressed button and what it will change; the style shows them after a moment.
  const waiting = new Map();
  const wait = (key, button) => {
    const marked = [dialog.open ? body : workspace];
    if (button) marked.push(button);
    waiting.set(key, marked);
    for (const element of marked) element.setAttribute("aria-busy", "true");
  };
  const ready = (key) => {
    const marked = waiting.get(key) ?? [];
    waiting.delete(key);
    for (const element of marked) element.removeAttribute("aria-busy");
  };
  // HTMX would send a second press after the first answer, even after a lost connection.
  document.addEventListener(
    "submit",
    (event) => {
      if (!event.target.classList.contains("htmx-request")) return;
      event.preventDefault();
      event.stopPropagation();
    },
    true,
  );
  // A form that HTMX leaves alone loads a whole page.
  document.addEventListener("submit", (event) => {
    if (!event.defaultPrevented) wait(event.target, event.submitter);
  });
  window.addEventListener("pageshow", () => {
    for (const key of [...waiting.keys()]) ready(key);
  });
  document.body.addEventListener("htmx:historyCacheMiss", (event) =>
    wait(event.detail.xhr),
  );
  for (const name of [
    "htmx:beforeSwap",
    "htmx:afterRequest",
    "htmx:historyCacheMissLoad",
  ]) {
    document.body.addEventListener(name, (event) => ready(event.detail.xhr));
  }

  document.body.addEventListener("htmx:beforeRequest", (event) => {
    const { target, xhr, requestConfig, elt } = event.detail;
    const inside = target.matches(".value");
    if (target !== body && target !== workspace && !inside) return;
    const { submitter } = requestConfig.triggeringEvent ?? {};
    // A refusal that needs more room than the cell opens the dialog.
    if (inside) opener = { id: `${target.id}-edit` };
    wait(xhr, submitter ?? elt.closest("a, button"));
    if (target !== body) return;
    if (!dialog.open) {
      const from = submitter ?? elt.closest("a, button");
      opener = { id: from?.id, menu: from?.closest("details.menu")?.id };
      const menu = document.getElementById(opener.menu ?? "");
      if (menu) menu.open = false;
    }
    pending = { xhr, path: requestConfig.path };
    if (changes(pending.path)) applied = true;
  });
  document.body.addEventListener("htmx:afterRequest", (event) => {
    if (event.detail.xhr === pending?.xhr) pending = null;
  });
  document.body.addEventListener("htmx:afterSwap", (event) => {
    if (event.target.matches(".value")) {
      if (event.target.id === event.detail.target.id) enter(event.target);
    } else if (event.detail.target === workspace) {
      restore();
      refocus();
    } else if (event.detail.target === body) {
      const heading = body.querySelector("h1");
      // Before it opens, so that a screen reader begins with this name.
      if (heading) {
        heading.id = "dialog-title";
        dialog.setAttribute("aria-labelledby", heading.id);
      } else dialog.removeAttribute("aria-labelledby");
      if (!dialog.open) dialog.showModal();
      dialog.scrollTo(0, 0);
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
    const { elt, requestConfig, target } = event.detail;
    if (changes(requestConfig.path)) {
      say(
        "Cannot reach the server. The outcome is unknown. Check the current state before trying again.",
      );
    } else if (elt.href && !dialog.open) {
      location.assign(elt.href);
    } else if (target.matches(".value")) {
      say("Cannot reach the server. The draft may lack this change.");
    } else if (target === body) {
      // Without its live commands a form still works.
      say("Cannot reach the server. Nothing ran.");
    }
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
    if (pending && changes(pending.path)) {
      // It cannot be taken back; its answer opens the dialog again.
      for (const input of body.querySelectorAll("[type=password]")) {
        input.value = "";
      }
      return;
    }
    pending?.xhr.abort();
    pending = null;
    // A passphrase or an old plan must not stay in the page.
    body.replaceChildren();
    refocus();
    if (!applied) return;
    applied = false;
    htmx.ajax("GET", location.pathname + location.search, {
      target: "#workspace",
      swap: "innerHTML",
    });
  });

  restore();
})();
