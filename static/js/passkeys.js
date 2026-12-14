// SPDX-License-Identifier: Apache-2.0
// Passkeys (WebAuthn) : ajout depuis la page de double authentification,
// connexion depuis la page de vérification.
(function () {
  "use strict";
  // Textes traduits, fournis par la page (bloc JSON, sans script en ligne).
  var TEXTS = {};
  try { TEXTS = JSON.parse((document.getElementById("passkey-i18n") || {}).textContent || "{}"); } catch (e) { TEXTS = {}; }
  function t(key) { return TEXTS[key] || key; }
  if (!window.PublicKeyCredential) { return; }

  function fromB64(s) {
    s = s.replace(/-/g, "+").replace(/_/g, "/");
    while (s.length % 4) { s += "="; }
    var bin = atob(s), out = new Uint8Array(bin.length);
    for (var i = 0; i < bin.length; i++) { out[i] = bin.charCodeAt(i); }
    return out.buffer;
  }
  function toB64(buf) {
    var bytes = new Uint8Array(buf), bin = "";
    for (var i = 0; i < bytes.length; i++) { bin += String.fromCharCode(bytes[i]); }
    return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  }
  function post(url, body) {
    return fetch(url, {
      method: "POST",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body || {})
    }).then(function (r) {
      return r.json().catch(function () { return {}; }).then(function (d) {
        if (!r.ok) { throw new Error(d.error || t("js_refused")); }
        return d;
      });
    });
  }
  function show(el, msg) {
    if (el) { el.textContent = msg; el.hidden = !msg; }
  }
  function reason(err) {
    if (err && err.name === "NotAllowedError") { return t("js_cancelled"); }
    if (err && err.name === "InvalidStateError") { return t("exists"); }
    return (err && err.message) || t("js_impossible");
  }

  var add = document.getElementById("passkey-add");
  if (add) {
    add.hidden = false;
    add.addEventListener("submit", function (ev) {
      ev.preventDefault();
      var error = document.getElementById("passkey-error");
      var name = add.querySelector("input[name=name]").value;
      show(error, "");
      post("/account/passkeys/options").then(function (o) {
        o.challenge = fromB64(o.challenge);
        o.user.id = fromB64(o.user.id);
        o.excludeCredentials = (o.excludeCredentials || []).map(function (c) { return { type: c.type, id: fromB64(c.id) }; });
        return navigator.credentials.create({ publicKey: o });
      }).then(function (cred) {
        return post("/account/passkeys", {
          name: name,
          clientDataJSON: toB64(cred.response.clientDataJSON),
          attestationObject: toB64(cred.response.attestationObject)
        });
      }).then(function () {
        window.location.reload();
      }).catch(function (err) { show(error, reason(err)); });
    });
  }

  var login = document.getElementById("passkey-login");
  if (login) {
    login.hidden = false;
    login.addEventListener("click", function () {
      var error = document.getElementById("passkey-error");
      show(error, "");
      post("/login/mfa/passkey/options").then(function (o) {
        o.challenge = fromB64(o.challenge);
        o.allowCredentials = o.allowCredentials.map(function (c) { return { type: c.type, id: fromB64(c.id) }; });
        return navigator.credentials.get({ publicKey: o });
      }).then(function (cred) {
        return post("/login/mfa/passkey", {
          id: toB64(cred.rawId),
          clientDataJSON: toB64(cred.response.clientDataJSON),
          authenticatorData: toB64(cred.response.authenticatorData),
          signature: toB64(cred.response.signature)
        });
      }).then(function (d) {
        window.location.assign(d.redirect || "/");
      }).catch(function (err) { show(error, reason(err)); });
    });
  }
})();
