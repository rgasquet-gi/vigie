// SPDX-License-Identifier: Apache-2.0
// Bouton « Signaler » pour Gmail (module complémentaire Google Workspace).
// Propriétés du script : VIGIE_URL (adresse de l'espace) et VIGIE_REPORT_KEY
// (Simulations → Signalements dans Vigie).

function onMessageOpen(e) {
  return CardService.newCardBuilder()
    .setHeader(CardService.newCardHeader().setTitle("Message suspect ?"))
    .addSection(
      CardService.newCardSection()
        .addWidget(CardService.newTextParagraph().setText(
          "Signalez-le à l'équipe de sécurité. N'ouvrez ni lien ni pièce jointe en attendant."))
        .addWidget(CardService.newTextButton()
          .setText("Signaler ce message")
          .setTextButtonStyle(CardService.TextButtonStyle.FILLED)
          .setOnClickAction(CardService.newAction()
            .setFunctionName("reportMessage")
            .setParameters({ messageId: e.gmail.messageId, accessToken: e.gmail.accessToken }))))
    .build();
}

function reportMessage(e) {
  var props = PropertiesService.getScriptProperties();
  var base = (props.getProperty("VIGIE_URL") || "").replace(/\/+$/, "");
  var key = props.getProperty("VIGIE_REPORT_KEY") || "";
  GmailApp.setCurrentMessageAccessToken(e.parameters.accessToken);
  var message = GmailApp.getMessageById(e.parameters.messageId);
  var raw = message.getRawContent();
  var headers = raw.split(/\r?\n\r?\n/)[0].slice(0, 32000);
  var payload = {
    source: "gmail",
    token: message.getHeader("X-Vigie-Simulation") || "",
    headers: headers,
    subject: message.getSubject(),
    from: message.getFrom(),
    reporter: Session.getActiveUser().getEmail()
  };
  var text;
  try {
    var resp = UrlFetchApp.fetch(base + "/addin/report/" + encodeURIComponent(key), {
      method: "post",
      contentType: "application/json",
      payload: JSON.stringify(payload),
      muteHttpExceptions: true,
      followRedirects: false
    });
    var data = JSON.parse(resp.getContentText() || "{}");
    text = data.message || "Signalement transmis.";
  } catch (err) {
    text = "Signalement impossible pour le moment : prévenez votre équipe de sécurité.";
  }
  return CardService.newActionResponseBuilder()
    .setNotification(CardService.newNotification().setText(text))
    .build();
}
