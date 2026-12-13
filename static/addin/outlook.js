// SPDX-License-Identifier: Apache-2.0
// Bouton « Signaler » d'Outlook : envoie les en-têtes du message lu à Vigie.
// La clé de l'espace figure dans l'adresse de cette page :
// /addin/outlook/<clé>/commands.html
/* global Office */
(function () {
  "use strict";

  function notify(item, message, isError) {
    item.notificationMessages.replaceAsync("vigie", {
      type: isError
        ? Office.MailboxEnums.ItemNotificationMessageType.ErrorMessage
        : Office.MailboxEnums.ItemNotificationMessageType.InformationalMessage,
      message: String(message).slice(0, 150),
      icon: "Icon.16",
      persistent: false,
    });
  }

  function send(item, headers, done) {
    var key = window.location.pathname.split("/")[3] || "";
    var body = {
      source: "outlook",
      headers: headers || "",
      subject: item.subject || "",
      from: item.from && item.from.emailAddress ? item.from.emailAddress : "",
      reporter: Office.context.mailbox.userProfile.emailAddress || "",
    };
    fetch("/addin/report/" + encodeURIComponent(key), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
      credentials: "omit",
    })
      .then(function (r) {
        return r.json().then(function (d) {
          notify(item, d.message || "Signalement transmis.", !r.ok);
        });
      })
      .catch(function () {
        notify(item, "Signalement impossible pour le moment : prévenez votre équipe de sécurité.", true);
      })
      .then(done, done);
  }

  function report(event) {
    var item = Office.context.mailbox.item;
    var done = function () {
      event.completed();
    };
    if (item.getAllInternetHeadersAsync) {
      item.getAllInternetHeadersAsync(function (res) {
        var ok = res.status === Office.AsyncResultStatus.Succeeded;
        send(item, ok ? res.value : "", done);
      });
    } else {
      send(item, "", done);
    }
  }

  Office.onReady(function () {
    if (Office.actions && Office.actions.associate) {
      Office.actions.associate("report", report);
    }
  });
  // Ancien mécanisme : fonction globale.
  window.report = report;
})();
