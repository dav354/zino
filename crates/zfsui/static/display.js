// Appearance for this browser tab. Without scripts or storage it follows the system.
"use strict";

(() => {
  const key = "zfsui.display";
  const allowed = {
    theme: [
      "system",
      "light",
      "dark",
      "nord",
      "dracula",
      "gruvbox-dark",
      "gruvbox-light",
      "rose-pine",
      "rose-pine-dawn",
      "github-dark",
      "github-light",
      "catppuccin-mocha",
      "catppuccin-latte",
      "solarized-dark",
      "solarized-light",
      "tokyo-night",
      "one-dark",
    ],
  };
  const root = document.documentElement;
  const choice = { theme: "system" };
  try {
    const saved = JSON.parse(sessionStorage.getItem(key));
    for (const name of Object.keys(allowed)) {
      if (allowed[name].includes(saved?.[name])) choice[name] = saved[name];
    }
  } catch {
    console.warn("Cannot restore display preferences.");
  }
  const apply = () => {
    // System leaves color-scheme to the operating system.
    if (choice.theme === "system") delete root.dataset.theme;
    else root.dataset.theme = choice.theme;
  };
  apply();

  // The settings page may arrive with a swap.
  const show = () => {
    const controls = document.getElementById("display-controls");
    if (!controls) return;
    for (const select of controls.querySelectorAll("select[data-display]")) {
      select.value = choice[select.dataset.display];
    }
    controls.hidden = false;
    document.getElementById("display-off").hidden = true;
  };
  document.addEventListener("DOMContentLoaded", show);
  document.addEventListener("htmx:afterSwap", show);
  document.addEventListener("change", ({ target }) => {
    const name = target.dataset?.display;
    if (!allowed[name]?.includes(target.value)) return;
    choice[name] = target.value;
    apply();
    try {
      sessionStorage.setItem(key, JSON.stringify(choice));
    } catch {
      console.warn("Cannot save display preferences in this tab.");
    }
  });
})();
