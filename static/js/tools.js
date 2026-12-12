// Vigie — outils d'auto-diagnostic exécutés localement. SPDX-License-Identifier: Apache-2.0
// Aucune donnée saisie n'est envoyée au serveur.
(function () {
  "use strict";

  // Bouton « Imprimer » des fiches (pas de gestionnaire en ligne : compatible CSP).
  document.querySelectorAll("[data-print]").forEach((b) => b.addEventListener("click", () => window.print()));

  // --- Testeur de mot de passe ------------------------------------------
  const pw = document.getElementById("pw");
  if (pw) {
    const COMMON = ["password", "motdepasse", "azerty", "qwerty", "123456", "admin", "bonjour", "soleil", "welcome", "entreprise"];
    const bar = document.getElementById("meter-bar");
    const verdict = document.getElementById("pw-verdict");
    const tips = document.getElementById("pw-tips");

    pw.addEventListener("input", () => {
      const v = pw.value;
      let pool = 0;
      if (/[a-z]/.test(v)) pool += 26;
      if (/[A-Z]/.test(v)) pool += 26;
      if (/[0-9]/.test(v)) pool += 10;
      if (/[^a-zA-Z0-9]/.test(v)) pool += 33;
      let bits = v.length * Math.log2(Math.max(pool, 1));
      const advice = [];
      const lower = v.toLowerCase();
      if (COMMON.some((w) => lower.includes(w))) { bits = Math.min(bits, 20); advice.push("Contient un mot de passe très courant."); }
      if (/(.)\1{2,}/.test(v)) { bits *= 0.8; advice.push("Évitez les caractères répétés."); }
      if (/(19|20)\d{2}/.test(v)) { bits *= 0.85; advice.push("Une année est facile à deviner."); }
      if (v.length < 12) advice.push("Visez au moins 12 caractères, idéalement une phrase de passe de 4 mots ou plus.");
      const levels = [
        [28, "Très faible", "#c53030"], [45, "Faible", "#dd6b20"],
        [60, "Moyen", "#b7791f"], [80, "Robuste", "#0e9f6e"], [Infinity, "Très robuste", "#0e9f6e"],
      ];
      const [, label, color] = levels.find(([max]) => bits < max);
      bar.style.width = v ? Math.min(100, bits / 1.0) + "%" : "0";
      bar.style.background = color;
      verdict.textContent = v ? `${label} (≈ ${Math.round(bits)} bits d'entropie estimée)` : "";
      tips.replaceChildren(...advice.map((t) => Object.assign(document.createElement("li"), { textContent: t })));
    });
  }

  // --- Analyseur de lien -------------------------------------------------
  const urlInput = document.getElementById("url");
  if (urlInput) {
    const verdict = document.getElementById("url-verdict");
    const list = document.getElementById("url-findings");
    const SHORTENERS = ["bit.ly", "tinyurl.com", "t.co", "goo.gl", "ow.ly", "is.gd", "buff.ly", "cutt.ly", "rebrand.ly"];
    const RISKY_TLDS = ["zip", "mov", "top", "xyz", "click", "country", "gq", "tk", "ml", "cf", "work", "rest"];
    const LURES = ["login", "signin", "verify", "verification", "account", "secure", "update", "password", "banking", "wallet", "invoice", "facture", "colis"];

    urlInput.addEventListener("input", () => {
      const raw = urlInput.value.trim();
      const findings = [];
      if (!raw) { verdict.textContent = ""; list.replaceChildren(); return; }
      let u;
      try { u = new URL(/^[a-z]+:\/\//i.test(raw) ? raw : "http://" + raw); }
      catch { verdict.textContent = "Adresse illisible."; list.replaceChildren(); return; }

      const host = u.hostname.toLowerCase();
      const labels = host.split(".");
      const tld = labels[labels.length - 1];
      if (u.protocol !== "https:") findings.push("Connexion non chiffrée (pas de https).");
      if (/^\d{1,3}(\.\d{1,3}){3}$/.test(host) || host.startsWith("[")) findings.push("Adresse IP à la place d'un nom de domaine.");
      if (host.includes("xn--")) findings.push("Nom de domaine en punycode (xn--) : il peut imiter visuellement un autre site.");
      if (raw.includes("@") && raw.indexOf("@") < (raw.indexOf("/", 8) === -1 ? raw.length : raw.indexOf("/", 8))) findings.push("Présence de « @ » avant le domaine : le vrai site est ce qui suit le @.");
      if (labels.length > 4) findings.push("Nombreux sous-domaines : le vrai domaine est la fin de l'adresse (" + labels.slice(-2).join(".") + ").");
      if (SHORTENERS.includes(host)) findings.push("Lien raccourci : la destination réelle est masquée.");
      if (RISKY_TLDS.includes(tld)) findings.push("Extension de domaine (." + tld + ") fréquemment utilisée dans des campagnes malveillantes.");
      if (/-{2,}|\d{4,}/.test(host)) findings.push("Nom de domaine inhabituel (tirets multiples ou longue suite de chiffres).");
      const path = (u.pathname + u.search).toLowerCase();
      const lures = LURES.filter((w) => path.includes(w) || labels.slice(0, -2).some((l) => l.includes(w)));
      if (lures.length) findings.push("Mots incitatifs dans l'adresse : " + lures.join(", ") + ".");
      if (raw.length > 120) findings.push("Adresse très longue, ce qui peut servir à masquer la destination.");

      verdict.textContent = findings.length === 0
        ? "Aucun signal d'alerte évident. Vérifiez quand même que le domaine (" + labels.slice(-2).join(".") + ") est bien celui attendu."
        : findings.length + " signal(aux) d'alerte : en cas de doute, ne cliquez pas et signalez.";
      list.replaceChildren(...findings.map((t) => Object.assign(document.createElement("li"), { textContent: t })));
    });
  }
})();
