// Appearance and density for this browser tab. Without scripts or storage the
// system appearance and compact spacing apply.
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
    density: ["compact", "comfortable"],
  };
  const root = document.documentElement;
  const choice = { theme: "system", density: "compact" };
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
    root.dataset.density = choice.density;
  };
  apply();

  document.addEventListener("DOMContentLoaded", () => {
    const controls = document.getElementById("display-controls");
    if (!controls) return;
    for (const select of controls.querySelectorAll("select[data-display]")) {
      const name = select.dataset.display;
      select.value = choice[name];
      select.addEventListener("change", () => {
        if (!allowed[name].includes(select.value)) return;
        choice[name] = select.value;
        apply();
        try {
          sessionStorage.setItem(key, JSON.stringify(choice));
        } catch {
          console.warn("Cannot save display preferences in this tab.");
        }
      });
    }
    controls.hidden = false;
  });
})();
