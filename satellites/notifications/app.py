#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Vigie — satellite « Notifications Teams, Slack et Google Chat ».

Publie dans un canal Teams, Slack ou Google Chat les événements choisis par chaque espace :
message suspect signalé, simulation signalée, module validé, certificat,
campagne lancée. Un clic sur une simulation n'est jamais nominatif.

Les adresses de webhook ne peuvent viser que Slack (hooks.slack.com),
Microsoft (webhook.office.com, flux Power Automate) ou Google Chat
(chat.googleapis.com/v1/spaces/…), ce qui interdit d'en faire un relais vers
le réseau interne.

Micro-quiz : une question courte publiée chaque semaine dans le canal, à
laquelle chacun répond dans Vigie (voir quiz.py). Les réponses sont anonymes.

Configuration :
  PORT, VIGIE_EXTENSION_SLUG (notifications), VIGIE_EXTENSION_SECRET, DATA_DIR
  QUIZ_TZ                fuseau du jour et de l'heure de publication (Europe/Paris)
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
import secrets
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from quiz import DAYS, QUESTIONS

try:
    from zoneinfo import ZoneInfo
    QUIZ_TZ = ZoneInfo(os.environ.get("QUIZ_TZ", "Europe/Paris"))
except Exception:  # base de fuseaux absente : heure UTC
    QUIZ_TZ = timezone.utc

PORT = int(os.environ.get("PORT", "8000"))
SLUG = os.environ.get("VIGIE_EXTENSION_SLUG", "notifications")
SECRET = os.environ.get("VIGIE_EXTENSION_SECRET", "")
DATA_DIR = os.environ.get("DATA_DIR", "/data")
ALLOW_HTTP = os.environ.get("NOTIFY_ALLOW_HTTP") == "true"
EXTRA_HOSTS = [h.strip() for h in os.environ.get("NOTIFY_ALLOWED_HOSTS", "").split(",") if h.strip()]
ALLOWED_SUFFIXES = ["hooks.slack.com", ".webhook.office.com", ".logic.azure.com", ".powerplatform.com",
                    "chat.googleapis.com"]
KINDS = {"teams": "Teams", "slack": "Slack", "gchat": "Google Chat"}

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
        for column in ("quiz_day INTEGER", "quiz_hour INTEGER NOT NULL DEFAULT 10"):
            try:
                c.execute("ALTER TABLE settings ADD COLUMN " + column)
            except sqlite3.OperationalError:
                pass  # colonne déjà présente
        c.execute("""CREATE TABLE IF NOT EXISTS quiz_posts (
            id TEXT PRIMARY KEY, tenant TEXT NOT NULL, question INTEGER NOT NULL, week TEXT NOT NULL,
            posted_at INTEGER NOT NULL)""")
        c.execute("""CREATE TABLE IF NOT EXISTS quiz_answers (
            post TEXT NOT NULL, who TEXT NOT NULL, choice INTEGER NOT NULL, correct INTEGER NOT NULL,
            PRIMARY KEY (post, who))""")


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
    if host == "chat.googleapis.com" and not p.path.startswith("/v1/spaces/"):
        ok = False
    if not ok:
        return ("Seuls les webhooks Slack (hooks.slack.com), Microsoft (Teams, Power Automate) et Google Chat "
                "(chat.googleapis.com/v1/spaces/…) sont acceptés.")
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
    if kind in ("slack", "gchat"):
        # Google Chat comprend la même syntaxe de lien que Slack.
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


def quiz_payload(kind, question, link):
    """Question et choix ; chaque choix ouvre la page de réponse, présélectionné."""
    q = QUESTIONS[question]
    if kind == "slack":
        lines = ["*Micro-quiz de la semaine* : %s" % q["q"]]
        lines += ["%s. <%s?c=%d|%s>" % (chr(65 + i), link, i, o) for i, o in enumerate(q["options"])]
        return {"text": "\n".join(lines)}
    if kind == "gchat":
        return {"cardsV2": [{"cardId": "vigie-quiz", "card": {
            "header": {"title": "Micro-quiz de la semaine"},
            "sections": [{"widgets": [
                {"textParagraph": {"text": q["q"]}},
                {"buttonList": {"buttons": [
                    {"text": "%s. %s" % (chr(65 + i), o), "onClick": {"openLink": {"url": "%s?c=%d" % (link, i)}}}
                    for i, o in enumerate(q["options"])]}},
            ]}],
        }}]}
    return {
        "type": "message",
        "attachments": [{
            "contentType": "application/vnd.microsoft.card.adaptive",
            "content": {
                "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
                "type": "AdaptiveCard", "version": "1.4",
                "body": [{"type": "TextBlock", "text": "Micro-quiz de la semaine", "weight": "Bolder"},
                         {"type": "TextBlock", "text": q["q"], "wrap": True}],
                "actions": [{"type": "Action.OpenUrl", "title": "%s. %s" % (chr(65 + i), o),
                             "url": "%s?c=%d" % (link, i)} for i, o in enumerate(q["options"])],
            },
        }],
    }


def week_of(now):
    y, w, _ = now.isocalendar()
    return "%d-W%02d" % (y, w)


def send_quiz(s, force=False):
    """Publie la question suivante de l'espace ; une seule par semaine hors envoi manuel."""
    now = datetime.now(QUIZ_TZ)
    week = week_of(now)
    with db() as c:
        if not force and c.execute("SELECT 1 FROM quiz_posts WHERE tenant = ? AND week = ?",
                                   (s["tenant"], week)).fetchone():
            return None
        n = c.execute("SELECT count(*) FROM quiz_posts WHERE tenant = ?", (s["tenant"],)).fetchone()[0]
    question = n % len(QUESTIONS)
    pid = secrets.token_urlsafe(12)
    link = "%s/m/%s/quiz/%s" % ((s["base_url"] or "").rstrip("/"), SLUG, pid)
    post(s["url"], quiz_payload(s["kind"], question, link))
    with db() as c:
        c.execute("INSERT INTO quiz_posts (id, tenant, question, week, posted_at) VALUES (?,?,?,?,?)",
                  (pid, s["tenant"], question, week, int(time.time())))
    log("quiz_posted", tenant=s["tenant"], question=question)
    return pid


def scheduler():
    """Chaque minute : publie le quiz des espaces dont le jour et l'heure sont venus."""
    while True:
        try:
            now = datetime.now(QUIZ_TZ)
            with db() as c:
                due = c.execute("SELECT * FROM settings WHERE quiz_day = ? AND quiz_hour <= ?",
                                (now.weekday(), now.hour)).fetchall()
            for s in due:
                if not check_url(s["url"]):
                    send_quiz(s)
        except Exception as err:  # le prochain passage réessaie
            log("quiz_error", error=str(err)[:200])
        time.sleep(60)


def who_key(who):
    """Identifiant anonyme et stable d'une personne (pas d'adresse en base)."""
    return sign("quiz:%s:%s" % (who["tenant"]["slug"], who["user"]["id"]))[:32]


def quiz_page(prefix, post_row, chosen=None, answer=None, stats=None):
    q = QUESTIONS[post_row["question"]]
    if answer is not None:
        ok = answer["correct"]
        verdict = ('<div class="alert success" role="status"><strong>Bonne réponse.</strong> %s</div>' if ok else
                   '<div class="alert warn" role="status"><strong>Pas tout à fait.</strong> La bonne réponse : '
                   '« %s ». %%s</div>' % e(q["options"][q["answer"]])) % e(q["why"])
        share = ('<p class="small muted">%d personne(s) ont répondu, %d %% de bonnes réponses.</p>' % stats
                 if stats else "")
        return ('<div class="page narrow"><h1>Micro-quiz</h1><p class="lead">%s</p><p>Votre réponse : « %s ».</p>'
                '%s%s<p><a href="/">Revenir à l\'accueil</a></p></div>'
                % (e(q["q"]), e(q["options"][answer["choice"]]), verdict, share))
    radios = "".join(
        '<label class="check"><input type="radio" name="c" value="%d" required%s> %s</label>'
        % (i, " checked" if chosen == i else "", e(o)) for i, o in enumerate(q["options"]))
    return ('<div class="page narrow"><h1>Micro-quiz</h1><form method="post" action="%s/quiz/%s" class="panel form">'
            '<fieldset><legend>%s</legend>%s</fieldset><div class="actions"><button class="btn">Valider ma réponse'
            '</button></div></form><p class="small muted">Réponse anonyme : votre administrateur ne voit que la '
            'participation et le taux de bonnes réponses.</p></div>'
            % (e(prefix), e(post_row["id"]), e(q["q"]), radios))


def quiz_stats(post_id):
    with db() as c:
        n, good = c.execute("SELECT count(*), coalesce(sum(correct), 0) FROM quiz_answers WHERE post = ?",
                            (post_id,)).fetchone()
    return (n, round(100 * good / n) if n else 0)


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """Les redirections ne sont jamais suivies : une adresse autorisée ne doit
    pas pouvoir renvoyer la requête vers le réseau interne."""

    def redirect_request(self, *args, **kwargs):
        return None


OPENER = urllib.request.build_opener(_NoRedirect)


def post(url, body):
    req = urllib.request.Request(url, data=json.dumps(body, ensure_ascii=False).encode(), method="POST",
                                 headers={"Content-Type": "application/json; charset=utf-8"})
    with OPENER.open(req, timeout=8) as r:
        r.read()


e = html.escape


def page(prefix, s, error="", message=""):
    kind = s["kind"] if s else "teams"
    chosen = json.loads(s["events"]) if s else DEFAULT_EVENTS
    boxes = "".join(
        '<label class="check"><input type="checkbox" name="events" value="%s"%s> %s</label>'
        % (code, " checked" if code in chosen else "", e(label)) for code, label in EVENTS)
    status = ('<p>Notifications actives vers <strong>%s</strong>.</p>' % KINDS.get(kind, "Teams")
              if s else '<p class="muted">Aucun canal configuré.</p>')
    alert = ('<div class="alert error" role="alert">%s</div>' % e(error) if error else "") + \
            ('<div class="alert success" role="status">%s</div>' % e(message) if message else "")
    test = ('<form method="post" action="%s/test" class="panel"><h2>Tester</h2>'
            '<button class="btn ghost">Envoyer un message de test</button></form>'
            '<form method="post" action="%s/delete" class="panel"><button class="btn ghost danger">'
            'Désactiver les notifications</button></form>' % (prefix, prefix)) if s else ""
    quiz = ""
    if s:
        with db() as c:
            recent = c.execute("SELECT * FROM quiz_posts WHERE tenant = ? ORDER BY posted_at DESC LIMIT 8",
                               (s["tenant"],)).fetchall()
        day = s["quiz_day"]
        days = '<option value="">Désactivé</option>' + "".join(
            '<option value="%d"%s>%s</option>' % (i, " selected" if day == i else "", d) for i, d in enumerate(DAYS))
        hours = "".join('<option value="%d"%s>%d h</option>' % (h, " selected" if s["quiz_hour"] == h else "", h)
                        for h in range(7, 20))
        rows = "".join('<tr><td>%s</td><td>%s</td><td class="num">%d</td><td class="num">%d %%</td></tr>'
                       % (e(datetime.fromtimestamp(r["posted_at"], QUIZ_TZ).strftime("%d/%m/%Y")),
                          e(QUESTIONS[r["question"]]["q"]), *quiz_stats(r["id"])) for r in recent)
        history = ('<div class="table-wrap"><table class="table"><thead><tr><th scope="col">Date</th>'
                   '<th scope="col">Question</th><th scope="col" class="num">Réponses</th>'
                   '<th scope="col" class="num">Bonnes réponses</th></tr></thead><tbody>%s</tbody></table></div>'
                   % rows) if rows else '<p class="muted">Aucune question publiée pour l\'instant.</p>'
        quiz = ('<form method="post" action="%s/quiz-settings" class="panel form"><h2>Micro-quiz</h2>'
                '<p class="small muted">Une question courte chaque semaine dans le canal ; chacun répond dans Vigie, '
                'de façon anonyme.</p><label>Jour <select name="day">%s</select></label>'
                '<label>Heure <select name="hour">%s</select></label>'
                '<div class="actions"><button class="btn">Enregistrer</button></div></form>'
                '<form method="post" action="%s/quiz-now" class="panel"><button class="btn ghost">Publier une '
                'question maintenant</button></form><section class="panel"><h2>Dernières questions</h2>%s</section>'
                % (prefix, days, hours, prefix, history))
    return (
        '<div class="page"><h1>Notifications Teams, Slack et Google Chat</h1><p class="lead muted">Prévenez votre équipe '
        'dans son canal habituel. Un clic sur une simulation n\'est jamais nominatif.</p>%s%s'
        '<form method="post" action="%s/" class="panel form"><h2>Canal</h2>'
        '<fieldset><legend>Outil</legend><label class="check"><input type="radio" name="kind" value="teams"%s> '
        'Microsoft Teams (flux « Workflows » ou webhook entrant)</label><label class="check"><input type="radio" '
        'name="kind" value="slack"%s> Slack (webhook entrant)</label><label class="check"><input type="radio" '
        'name="kind" value="gchat"%s> Google Chat (webhook d\'un espace)</label></fieldset>'
        '<label>Adresse du webhook <span class="hint">%s</span><input name="url" type="password" '
        'autocomplete="off"%s></label><fieldset><legend>Événements</legend>%s</fieldset>'
        '<div class="actions"><button class="btn">Enregistrer</button></div></form>%s%s</div>'
        % (alert, status, prefix, " checked" if kind == "teams" else "", " checked" if kind == "slack" else "",
           " checked" if kind == "gchat" else "",
           "Enregistrée : laissez vide pour la conserver." if s else "Fournie par Teams, Slack ou Google Chat.",
           "" if s else " required", boxes, quiz, test))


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
        if path.startswith("/quiz/"):
            return self.quiz(path[len("/quiz/"):], None)
        return self.send(404, "Page introuvable.")

    def member(self):
        """Toute personne connectée de l'espace (micro-quiz)."""
        who = verify_identity(self.headers.get("X-Vigie-Identity"))
        if not who:
            self.send(401, "Identité absente ou invalide.")
        return who

    def quiz(self, post_id, form):
        who = self.member()
        if not who:
            return None
        with db() as c:
            row = c.execute("SELECT * FROM quiz_posts WHERE id = ? AND tenant = ?",
                            (post_id, who["tenant"]["slug"])).fetchone()
            if not row:
                return self.html('<div class="page narrow"><h1>Micro-quiz</h1><p>Cette question n\'existe pas '
                                 'ou n\'est plus disponible.</p></div>', 404)
            key = who_key(who)
            done = c.execute("SELECT choice, correct FROM quiz_answers WHERE post = ? AND who = ?",
                             (post_id, key)).fetchone()
            q = QUESTIONS[row["question"]]
            if form is not None and not done:
                try:
                    choice = int((form.get("c") or ["-1"])[0])
                except ValueError:
                    choice = -1
                if not 0 <= choice < len(q["options"]):
                    return self.html(quiz_page(self.prefix, row), 400)
                c.execute("INSERT INTO quiz_answers (post, who, choice, correct) VALUES (?,?,?,?)",
                          (post_id, key, choice, int(choice == q["answer"])))
                done = {"choice": choice, "correct": choice == q["answer"]}
                log("quiz_answered", tenant=who["tenant"]["slug"])
        if done:
            return self.html(quiz_page(self.prefix, row, answer=done, stats=quiz_stats(post_id)))
        query = urllib.parse.parse_qs(urllib.parse.urlsplit(self.path).query)
        try:
            chosen = int((query.get("c") or ["-1"])[0])
        except ValueError:
            chosen = None
        return self.html(quiz_page(self.prefix, row, chosen=chosen))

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
        if path.startswith("/quiz/"):
            return self.quiz(path[len("/quiz/"):], urllib.parse.parse_qs(body))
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
            if kind not in KINDS:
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
        if path == "/quiz-settings":
            if not current:
                return self.send(303, "", headers=[("Location", self.prefix + "/")])
            form = urllib.parse.parse_qs(body)
            day, hour = (form.get("day") or [""])[0], (form.get("hour") or ["10"])[0]
            day = int(day) if day.isdigit() and int(day) < 7 else None
            hour = int(hour) if hour.isdigit() and 7 <= int(hour) <= 19 else 10
            with db() as c:
                c.execute("UPDATE settings SET quiz_day = ?, quiz_hour = ? WHERE tenant = ?", (day, hour, tenant))
            msg = ("Micro-quiz chaque %s à %d h." % (DAYS[day], hour)) if day is not None else "Micro-quiz désactivé."
            return self.html(page(self.prefix, self.settings(tenant), message=msg))
        if path == "/quiz-now":
            if not current:
                return self.send(303, "", headers=[("Location", self.prefix + "/")])
            try:
                send_quiz(current, force=True)
                return self.html(page(self.prefix, self.settings(tenant), message="Question publiée."))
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
    threading.Thread(target=scheduler, daemon=True).start()
    log("start", port=PORT)
    ThreadingHTTPServer(("0.0.0.0", PORT), Handler).serve_forever()


if __name__ == "__main__":
    main()
