// Vigie — outils d'auto-diagnostic exécutés localement. SPDX-License-Identifier: Apache-2.0
// Aucune donnée saisie n'est envoyée au serveur.
(function () {
  "use strict";
  // Textes traduits, fournis par la page (bloc JSON, sans script en ligne).
  let TEXTS = {};
  try { TEXTS = JSON.parse(document.getElementById("tools-i18n")?.textContent || "{}"); } catch { TEXTS = {}; }
  const t = (key, args = {}) =>
    (TEXTS[key] || key).replace(/\{(\w+)\}/g, (m, name) => (name in args ? String(args[name]) : m));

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
      if (COMMON.some((w) => lower.includes(w))) { bits = Math.min(bits, 20); advice.push(t("pw_common")); }
      if (/(.)\1{2,}/.test(v)) { bits *= 0.8; advice.push(t("pw_repeat")); }
      if (/(19|20)\d{2}/.test(v)) { bits *= 0.85; advice.push(t("pw_year")); }
      if (v.length < 12) advice.push(t("pw_length"));
      const levels = [
        [28, t("pw_very_weak"), "#c53030"], [45, t("pw_weak"), "#dd6b20"],
        [60, t("pw_medium"), "#b7791f"], [80, t("pw_strong"), "#0e9f6e"], [Infinity, t("pw_very_strong"), "#0e9f6e"],
      ];
      const [, label, color] = levels.find(([max]) => bits < max);
      bar.style.width = v ? Math.min(100, bits / 1.0) + "%" : "0";
      bar.style.background = color;
      verdict.textContent = v ? t("pw_verdict", { label, bits: Math.round(bits) }) : "";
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
      catch { verdict.textContent = t("url_unreadable"); list.replaceChildren(); return; }

      const host = u.hostname.toLowerCase();
      const labels = host.split(".");
      const tld = labels[labels.length - 1];
      if (u.protocol !== "https:") findings.push(t("url_http"));
      if (/^\d{1,3}(\.\d{1,3}){3}$/.test(host) || host.startsWith("[")) findings.push(t("url_ip"));
      if (host.includes("xn--")) findings.push(t("url_punycode"));
      if (raw.includes("@") && raw.indexOf("@") < (raw.indexOf("/", 8) === -1 ? raw.length : raw.indexOf("/", 8))) findings.push(t("url_at"));
      if (labels.length > 4) findings.push(t("url_subdomains", { domain: labels.slice(-2).join(".") }));
      if (SHORTENERS.includes(host)) findings.push(t("url_shortener"));
      if (RISKY_TLDS.includes(tld)) findings.push(t("url_tld", { tld }));
      if (/-{2,}|\d{4,}/.test(host)) findings.push(t("url_odd"));
      const path = (u.pathname + u.search).toLowerCase();
      const lures = LURES.filter((w) => path.includes(w) || labels.slice(0, -2).some((l) => l.includes(w)));
      if (lures.length) findings.push(t("url_lures", { words: lures.join(", ") }));
      if (raw.length > 120) findings.push(t("url_long"));

      verdict.textContent = findings.length === 0
        ? t("url_clean", { domain: labels.slice(-2).join(".") })
        : t("url_count", { n: findings.length });
      list.replaceChildren(...findings.map((t) => Object.assign(document.createElement("li"), { textContent: t })));
    });
  }
})();
