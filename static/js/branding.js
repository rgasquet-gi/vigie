// Vigie — aperçu en direct de la personnalisation. SPDX-License-Identifier: Apache-2.0
// Facultatif : sans JavaScript, le formulaire fonctionne normalement.
(function () {
  "use strict";
  const color = document.getElementById("brand-color");
  const name = document.getElementById("brand-name");
  const preview = document.getElementById("brand-preview");
  const warning = document.getElementById("contrast-warning");
  if (!color || !preview) return;

  // Même règle que le serveur : contraste d'au moins 4,5:1 avec le texte blanc.
  function contrastWithWhite(hex) {
    const c = (i) => {
      const v = parseInt(hex.substr(i, 2), 16) / 255;
      return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
    };
    return 1.05 / (0.2126 * c(0) + 0.7152 * c(2) + 0.0722 * c(4) + 0.05);
  }

  function apply() {
    const value = color.value.toLowerCase();
    preview.style.setProperty("--preview", value);
    document.querySelectorAll(".swatch").forEach((s) => s.setAttribute("aria-pressed", String(s.dataset.color === value)));
    if (warning) warning.hidden = contrastWithWhite(value.replace("#", "")) >= 4.5;
  }

  document.querySelectorAll(".swatch").forEach((s) =>
    s.addEventListener("click", () => {
      color.value = s.dataset.color;
      apply();
    })
  );
  color.addEventListener("input", apply);
  if (name) {
    name.addEventListener("input", () => {
      const v = name.value.trim() || "Votre espace";
      document.getElementById("preview-name").textContent = v;
      document.getElementById("preview-initial").textContent = v[0].toUpperCase();
    });
  }
  apply();
})();
