// Vigie — site de présentation. SPDX-License-Identifier: Apache-2.0
(function () {
  "use strict";

  // Onglets d'installation (navigation au clavier comprise).
  const tabs = Array.from(document.querySelectorAll('[role="tab"]'));
  function select(tab) {
    tabs.forEach((t) => {
      const on = t === tab;
      t.setAttribute("aria-selected", String(on));
      t.tabIndex = on ? 0 : -1;
      document.getElementById(t.getAttribute("aria-controls")).hidden = !on;
    });
  }
  tabs.forEach((tab, i) => {
    tab.addEventListener("click", () => select(tab));
    tab.addEventListener("keydown", (e) => {
      if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
      const next = tabs[(i + (e.key === "ArrowRight" ? 1 : tabs.length - 1)) % tabs.length];
      select(next);
      next.focus();
    });
  });

  // Copie de la commande affichée.
  const copy = document.querySelector(".copy");
  if (copy && navigator.clipboard) {
    copy.addEventListener("click", async () => {
      const panel = document.querySelector('[role="tabpanel"]:not([hidden]) code');
      try {
        await navigator.clipboard.writeText(panel.textContent);
        copy.textContent = "Copié";
        setTimeout(() => (copy.textContent = "Copier"), 1800);
      } catch {
        copy.textContent = "Copie impossible";
      }
    });
  } else if (copy) {
    copy.hidden = true;
  }

  // Démonstration de marque blanche.
  const name = document.getElementById("wl-name");
  const color = document.getElementById("wl-color");
  const mock = document.getElementById("wl-mock");
  const mockName = document.getElementById("wl-mock-name");
  if (name && color && mock) {
    name.addEventListener("input", () => (mockName.textContent = name.value.trim() || "Votre espace"));
    color.addEventListener("input", () => mock.style.setProperty("--brand", color.value));
  }
})();
