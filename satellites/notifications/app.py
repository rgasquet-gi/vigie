#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Vigie — satellite « Notifications Teams et Slack ».

Publie dans un canal Teams ou Slack les événements choisis par chaque espace :
message suspect signalé, simulation signalée, module validé, certificat,
campagne lancée. Un clic sur une simulation n'est jamais nominatif.

Les adresses de webhook ne peuvent viser que Slack (hooks.slack.com) ou
Microsoft (webhook.office.com, flux Power Automate), ce qui interdit d'en
faire un relais vers le réseau interne.

Configuration :
  PORT, VIGIE_EXTENSION_SLUG (notifications), VIGIE_EXTENSION_SECRET, DATA_DIR
  NOTIFY_ALLOWED_HOSTS   hôtes autorisés en plus (tests), séparés par des virgules
  NOTIFY_ALLOW_HTTP      true : accepte http:// (tests uniquement)
"""
import base64
import hashlib
import hmac
import html
import json
import os
import sqlite3
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(os.environ.get("PORT", "8000"))
SLUG = os.environ.get("VIGIE_EXTENSION_SLUG", "notifications")
SECRET = os.environ.get("VIGIE_EXTENSION_SECRET", "")
DATA_DIR = os.environ.get("DATA_DIR", "/data")
ALLOW_HTTP = os.environ.get("NOTIFY_ALLOW_HTTP") == "true"
EXTRA_HOSTS = [h.strip() for h in os.environ.get("NOTIFY_ALLOWED_HOSTS", "").split(",") if h.strip()]
ALLOWED_SUFFIXES = ["hooks.slack.com", ".webhook.office.com", ".logic.azure.com", ".powerplatform.com"]

EVENTS = [
    ("report.suspicious", "Message suspect signalé"),
    ("simulation.reported", "Simulation signalée (bon réflexe)"),
    ("simulation.clicked", "Clic sur une simulation (sans nom)"),
    ("course.completed", "Module validé"),
    ("certificate.issued", "Certificat délivré"),
    ("campaign.launched", "Campagne lancée"),
]
DEFAULT_EVENTS = ["report.suspicious", "campaign.launched"]


def log(event, **fields):
    print(json.dumps({"event": event, **fields}, ensure_ascii=False), flush=True)


def db():
    conn = sqlite3.connect(os.path.join(DATA_DIR, "notifications.db"), timeout=10)
    conn.row_factory = sqlite3.Row
    return conn


def migrate():
    os.makedirs(DATA_DIR, exist_ok=True)
    with db() as c:
        c.execute("""CREATE TABLE IF NOT EXISTS settings (
            tenant TEXT PRIMARY KEY, kind TEXT NOT NULL, url TEXT NOT NULL, events TEXT NOT NULL,
            base_url TEXT NOT NULL, updated_at INTEGER NOT NULL)""")


def sign(message):
    return hmac.new(SECRET.encode(), message.encode(), hashlib.sha256).hexdigest()


def verify_identity(header):
    body, _, mac = (header or "").rpartition(".")
    if not body or not hmac.compare_digest(sign(body), mac):
        return None
    try:
        data = json.loads(base64.urlsafe_b64decode(body + "=" * (-len(body) % 4)))
    except ValueError:
        return None
    if data.get("ext") != SLUG or data.get("exp", 0) < time.time():
        return None
    return data


def verify_event(headers, body):
    parts = dict(p.split("=", 1) for p in headers.get("X-Vigie-Signature", "").split(",") if "=" in p)
    try:
        fresh = abs(time.time() - int(parts.get("t", "0"))) <= 300
    except ValueError:
        return False
    return fresh and hmac.compare_digest(sign("%s.%s" % (parts.get("t", ""), body)), parts.get("v1", ""))


def check_url(url):
    """Webhook Slack ou Microsoft uniquement (pas de relais vers le réseau interne)."""
    p = urllib.parse.urlsplit(url)
    if p.scheme != "https" and not (ALLOW_HTTP and p.scheme == "http"):
        return "L'adresse doit commencer par https://."
    host = (p.hostname or "").lower()
    if p.username or p.password:
        return "Identifiants interdits dans l'adresse."
    ok = host in EXTRA_HOSTS or any(host.endswith(sfx) if sfx.startswith(".") else host == sfx
                                    for sfx in ALLOWED_SUFFIXES)
    if not ok:
        return "Seuls les webhooks Slack (hooks.slack.com) et Microsoft (Teams, Power Automate) sont acceptés."
    return None


def text_for(event, base_url):
    t, d = event.get("type"), event.get("data") or {}
    link = base_url.rstrip("/")
    if t == "report.suspicious":
        return ("Message suspect signalé%s : à examiner." % (" par %s" % d["reporter"] if d.get("reporter") else ""),
                link + "/phishing/reports")
    if t == "simulation.reported":
        return ("Bon réflexe : une simulation vient d'être signalée.", link + "/phishing")
    if t == "simulation.clicked":
        return ("Un collaborateur a cliqué sur une simulation : il vient d'apprendre que c'était un exercice.",
                link + "/phishing")
    if t == "course.completed":
        return ("Un module de formation vient d'être validé%s." % (" : « %s »" % d["course"] if d.get("course") else ""),
                link + "/dashboard")
    if t == "certificate.issued":
        return ("Un certificat de fin de parcours vient d'être délivré.", link + "/dashboard")
    if t == "campaign.launched":
        return ("Campagne de simulation lancée%s." % (" : « %s »" % d["name"] if d.get("name") else ""),
                link + "/phishing")
    return None, None


def payload(kind, text, link):
    if kind == "slack":
        return {"text": "%s <%s|Ouvrir Vigie>" % (text, link)}
    return {
        "type": "message",
        "attachments": [{
            "contentType": "application/vnd.microsoft.card.adaptive",
            "content": {
                "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
                "type": "AdaptiveCard", "version": "1.4",
                "body": [{"type": "TextBlock", "text": text, "wrap": True}],
                "actions": [{"type": "Action.OpenUrl", "title": "Ouvrir Vigie", "url": link}],
            },
        }],
    }


def post(url, body):
    req = urllib.request.Request(url, data=json.dumps(body, ensure_ascii=False).encode(), method="POST",
                                 headers={"Content-Type": "application/json; charset=utf-8"})
    with urllib.request.urlopen(req, timeout=8) as r:
        r.read()


e = html.escape


def page(prefix, s, error="", message=""):
    kind = s["kind"] if s else "teams"
    chosen = json.loads(s["events"]) if s else DEFAULT_EVENTS
    boxes = "".join(
        '<label class="check"><input type="checkbox" name="events" value="%s"%s> %s</label>'
        % (code, " checked" if code in chosen else "", e(label)) for code, label in EVENTS)
    status = ('<p>Notifications actives vers <strong>%s</strong>.</p>' % ("Slack" if kind == "slack" else "Teams")
              if s else '<p class="muted">Aucun canal configuré.</p>')
    alert = ('<div class="alert error" role="alert">%s</div>' % e(error) if error else "") + \
            ('<div class="alert success" role="status">%s</div>' % e(message) if message else "")
    test = ('<form method="post" action="%s/test" class="panel"><h2>Tester</h2>'
            '<button class="btn ghost">Envoyer un message de test</button></form>'
            '<form method="post" action="%s/delete" class="panel"><button class="btn ghost danger">'
            'Désactiver les notifications</button></form>' % (prefix, prefix)) if s else ""
    return (
        '<div class="page"><h1>Notifications Teams et Slack</h1><p class="lead muted">Prévenez votre équipe '
        'dans son canal habituel. Un clic sur une simulation n\'est jamais nominatif.</p>%s%s'
        '<form method="post" action="%s/" class="panel form"><h2>Canal</h2>'
        '<fieldset><legend>Outil</legend><label class="check"><input type="radio" name="kind" value="teams"%s> '
        'Microsoft Teams (flux « Workflows » ou webhook entrant)</label><label class="check"><input type="radio" '
        'name="kind" value="slack"%s> Slack (webhook entrant)</label></fieldset>'
        '<label>Adresse du webhook <span class="hint">%s</span><input name="url" type="password" '
        'autocomplete="off"%s></label><fieldset><legend>Événements</legend>%s</fieldset>'
        '<div class="actions"><button class="btn">Enregistrer</button></div></form>%s</div>'
        % (alert, status, prefix, " checked" if kind == "teams" else "", " checked" if kind == "slack" else "",
           "Enregistrée : laissez vide pour la conserver." if s else "Fournie par Teams ou Slack.",
           "" if s else " required", boxes, test))


class Handler(BaseHTTPRequestHandler):
    server_version = "VigieNotifications/1"
    sys_version = ""

    def log_message(self, fmt, *args):
        pass

    def send(self, code, body="", ctype="text/plain; charset=utf-8", headers=()):
        data = body.encode() if isinstance(body, str) else body
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        for k, v in headers:
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(data)

    def html(self, body, code=200):
        self.send(code, body, "text/html; charset=utf-8",
                  [("X-Vigie-Layout", "fragment"), ("X-Vigie-Title", "Notifications"), ("Cache-Control", "no-store")])

    @property
    def prefix(self):
        return self.headers.get("X-Forwarded-Prefix", "/m/%s" % SLUG)

    def admin(self):
        who = verify_identity(self.headers.get("X-Vigie-Identity"))
        if not who:
            self.send(401, "Identité absente ou invalide.")
            return None
        if who["user"]["role"] != "admin":
            self.send(403, "Réservé aux administrateurs.")
            return None
        return who

    def settings(self, tenant):
        with db() as c:
            return c.execute("SELECT * FROM settings WHERE tenant = ?", (tenant,)).fetchone()

    def do_GET(self):
        path = urllib.parse.urlsplit(self.path).path
        if path == "/health":
            return self.send(200, "ok")
        if path in ("/", ""):
            who = self.admin()
            if who:
                self.html(page(self.prefix, self.settings(who["tenant"]["slug"])))
            return None
        return self.send(404, "Page introuvable.")

    def do_POST(self):
        path = urllib.parse.urlsplit(self.path).path
        length = int(self.headers.get("Content-Length") or 0)
        if length > 256 * 1024:
            return self.send(413, "Trop volumineux.")
        body = self.rfile.read(length).decode("utf-8", "replace")
        if path == "/vigie/events":
            if not verify_event(self.headers, body):
                return self.send(401, "Signature invalide.")
            return self.deliver(json.loads(body or "{}"))
        who = self.admin()
        if not who:
            return None
        tenant = who["tenant"]["slug"]
        current = self.settings(tenant)
        if path in ("/", ""):
            form = urllib.parse.parse_qs(body)
            kind = (form.get("kind") or ["teams"])[0]
            url = (form.get("url") or [""])[0].strip() or (current["url"] if current else "")
            events = [ev for ev in form.get("events", []) if ev in dict(EVENTS)]
            if kind not in ("teams", "slack"):
                return self.html(page(self.prefix, current, "Outil inconnu."), 400)
            err = check_url(url) if url else "Adresse du webhook requise."
            if err:
                return self.html(page(self.prefix, current, err), 400)
            with db() as c:
                c.execute("INSERT INTO settings (tenant, kind, url, events, base_url, updated_at) VALUES (?,?,?,?,?,?) "
                          "ON CONFLICT(tenant) DO UPDATE SET kind=excluded.kind, url=excluded.url, "
                          "events=excluded.events, base_url=excluded.base_url, updated_at=excluded.updated_at",
                          (tenant, kind, url, json.dumps(events), self.headers.get("X-Vigie-Base-Url", ""),
                           int(time.time())))
            log("settings_saved", tenant=tenant, kind=kind, by=who["user"]["email"])
            return self.html(page(self.prefix, self.settings(tenant), message="Notifications enregistrées."))
        if path == "/test":
            if not current:
                return self.send(303, "", headers=[("Location", self.prefix + "/")])
            try:
                post(current["url"], payload(current["kind"], "Test : les notifications de Vigie arrivent bien ici.",
                                             current["base_url"] or "https://"))
                return self.html(page(self.prefix, current, message="Message de test envoyé."))
            except (urllib.error.URLError, ValueError) as err:
                return self.html(page(self.prefix, current, "Échec de l'envoi : %s" % err), 502)
        if path == "/delete":
            with db() as c:
                c.execute("DELETE FROM settings WHERE tenant = ?", (tenant,))
            return self.send(303, "", headers=[("Location", self.prefix + "/")])
        return self.send(404, "Page introuvable.")

    def deliver(self, event):
        s = self.settings(event.get("tenant", ""))
        if not s or event.get("type") not in json.loads(s["events"]):
            return self.send(204)
        if check_url(s["url"]):
            return self.send(204)
        text, link = text_for(event, s["base_url"] or "")
        if not text:
            return self.send(204)
        try:
            post(s["url"], payload(s["kind"], text, link))
        except (urllib.error.URLError, ValueError) as err:
            # Vigie retentera la livraison (1 min, 5 min, 30 min…).
            log("notify_error", tenant=event.get("tenant"), error=str(err)[:200])
            return self.send(502, "Canal injoignable.")
        log("notified", tenant=event.get("tenant"), type=event.get("type"))
        return self.send(204)


def main():
    if len(SECRET) < 32:
        sys.exit("VIGIE_EXTENSION_SECRET : 32 caractères au moins requis")
    migrate()
    log("start", port=PORT)
    ThreadingHTTPServer(("0.0.0.0", PORT), Handler).serve_forever()


if __name__ == "__main__":
    main()
