#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Vigie — satellite « Simulations SMS » (smishing).

Module satellite de référence : il suit le contrat décrit dans
docs/src/utiliser/satellites.md et n'utilise que la bibliothèque standard.

- Les responsables et administrateurs voient les campagnes ; les
  administrateurs les créent (message, service visé, module de formation).
- Les destinataires sont les comptes actifs de l'espace qui ont un numéro de
  téléphone, lus par l'API de Vigie.
- Un clic sur le lien du SMS mène à une page d'explication aux couleurs de
  l'espace et, si la campagne le prévoit, assigne aussitôt un module de
  formation (formation juste à temps).

Configuration (variables d'environnement) :
  PORT                     port d'écoute (8000)
  VIGIE_URL                adresse interne de Vigie (http://vigie:80)
  VIGIE_EXTENSION_SLUG     identifiant du satellite (sms)
  VIGIE_EXTENSION_SECRET   secret partagé avec Vigie
  DATA_DIR                 dossier de la base SQLite (/data)
  SMS_PROVIDER             log (défaut : SMS journalisés, pas envoyés), twilio ou brevo
  SMS_SENDER               expéditeur affiché (11 caractères, selon l'opérateur)
  SMS_RATE                 SMS envoyés par seconde (5)
  SMS_OUTBOX               fichier où écrire les SMS en mode log (tests)
  TWILIO_ACCOUNT_SID, TWILIO_AUTH_TOKEN, TWILIO_FROM
  BREVO_API_KEY
"""
import base64
import hashlib
import hmac
import html
import json
import os
import re
import secrets
import sqlite3
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(os.environ.get("PORT", "8000"))
VIGIE_URL = os.environ.get("VIGIE_URL", "http://127.0.0.1:8080").rstrip("/")
SLUG = os.environ.get("VIGIE_EXTENSION_SLUG", "sms")
SECRET = os.environ.get("VIGIE_EXTENSION_SECRET", "")
DATA_DIR = os.environ.get("DATA_DIR", "/data")
PROVIDER = os.environ.get("SMS_PROVIDER", "log")
SENDER = os.environ.get("SMS_SENDER", "Info")
RATE = max(0.2, float(os.environ.get("SMS_RATE", "5")))
OUTBOX = os.environ.get("SMS_OUTBOX", "")
MAX_RECIPIENTS = 5000
MAX_BODY = 64 * 1024

DEFAULT_MESSAGE = "{prenom}, votre colis n'a pas pu être livré. Reprogrammez la livraison : {lien}"
TOKEN_RE = re.compile(r"^[A-Za-z0-9_-]{16,64}$")


def log(event, **fields):
    print(json.dumps({"event": event, **fields}, ensure_ascii=False), flush=True)


# --- Stockage ---------------------------------------------------------------

def db():
    conn = sqlite3.connect(os.path.join(DATA_DIR, "sms.db"), timeout=10)
    conn.row_factory = sqlite3.Row
    return conn


def migrate():
    os.makedirs(DATA_DIR, exist_ok=True)
    with db() as c:
        c.execute("PRAGMA journal_mode=WAL")
        c.executescript(
            """
            CREATE TABLE IF NOT EXISTS campaigns (
                id INTEGER PRIMARY KEY,
                tenant TEXT NOT NULL,
                base_url TEXT NOT NULL,
                name TEXT NOT NULL,
                message TEXT NOT NULL,
                department TEXT,
                course_id TEXT,
                course_title TEXT,
                created_by TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS recipients (
                id INTEGER PRIMARY KEY,
                campaign_id INTEGER NOT NULL REFERENCES campaigns(id),
                user_id TEXT NOT NULL,
                name TEXT NOT NULL,
                department TEXT NOT NULL,
                phone TEXT NOT NULL,
                token TEXT NOT NULL UNIQUE,
                sent_at INTEGER,
                send_error TEXT,
                attempts INTEGER NOT NULL DEFAULT 0,
                clicked_at INTEGER,
                assigned INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS recipients_campaign ON recipients(campaign_id);
            CREATE INDEX IF NOT EXISTS campaigns_tenant ON campaigns(tenant);
            """
        )


# --- Contrat Vigie ----------------------------------------------------------

def sign(message):
    return hmac.new(SECRET.encode(), message.encode(), hashlib.sha256).hexdigest()


def verify_identity(header):
    """Charge utile de X-Vigie-Identity si la signature est bonne et le jeton valide."""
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


def api(method, path, tenant, base_url, payload=None):
    """Appel de l'API REST de Vigie pour un espace (signature « Extension »)."""
    ts = int(time.time())
    nonce = secrets.token_urlsafe(18)  # usage unique : une signature interceptée ne se rejoue pas
    host = urllib.parse.urlsplit(base_url).netloc
    headers = {
        "Authorization": "Extension %s:%d:%s:%s" % (SLUG, ts, nonce, sign("%s:%s:%d:%s" % (SLUG, tenant, ts, nonce))),
        "Host": host,
        "Accept": "application/json",
    }
    data = None
    if payload is not None:
        data = json.dumps(payload).encode()
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(VIGIE_URL + path, data=data, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=10) as r:
        return json.loads(r.read() or b"{}")


def all_users(tenant, base_url):
    users, offset = [], 0
    while True:
        page = api("GET", "/api/v1/users?limit=500&offset=%d" % offset, tenant, base_url)["data"]
        users += page
        if len(page) < 500 or len(users) >= 50000:
            return users
        offset += 500


# --- Envoi des SMS -----------------------------------------------------------

class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """Les redirections ne sont jamais suivies : une adresse autorisée ne doit
    pas pouvoir renvoyer la requête vers le réseau interne."""

    def redirect_request(self, *args, **kwargs):
        return None


OPENER = urllib.request.build_opener(_NoRedirect)


def send_sms(phone, text):
    if PROVIDER == "log":
        log("sms", to=phone, text=text)
        if OUTBOX:
            with open(OUTBOX, "a", encoding="utf-8") as f:
                f.write(json.dumps({"to": phone, "text": text}, ensure_ascii=False) + "\n")
        return
    if PROVIDER == "twilio":
        sid = os.environ["TWILIO_ACCOUNT_SID"]
        auth = base64.b64encode(("%s:%s" % (sid, os.environ["TWILIO_AUTH_TOKEN"])).encode()).decode()
        req = urllib.request.Request(
            "https://api.twilio.com/2010-04-01/Accounts/%s/Messages.json" % urllib.parse.quote(sid),
            data=urllib.parse.urlencode({"To": phone, "From": os.environ["TWILIO_FROM"], "Body": text}).encode(),
            headers={"Authorization": "Basic " + auth},
            method="POST",
        )
    elif PROVIDER == "brevo":
        req = urllib.request.Request(
            "https://api.brevo.com/v3/transactionalSMS/sms",
            data=json.dumps({"sender": SENDER, "recipient": phone.lstrip("+"), "content": text,
                             "type": "transactional"}).encode(),
            headers={"api-key": os.environ["BREVO_API_KEY"], "Content-Type": "application/json"},
            method="POST",
        )
    else:
        raise RuntimeError("SMS_PROVIDER inconnu : %s" % PROVIDER)
    with OPENER.open(req, timeout=15) as r:
        r.read()


def first_name(name):
    return (name or "").split(" ")[0] or "Bonjour"


def render_message(template, name, link):
    return template.replace("{prenom}", first_name(name)).replace("{lien}", link)


def sender_loop():
    """Envoie les SMS en attente, au rythme SMS_RATE ; trois tentatives au plus."""
    while True:
        try:
            with db() as c:
                rows = c.execute(
                    "SELECT r.id, r.name, r.phone, r.token, c.message, c.base_url FROM recipients r "
                    "JOIN campaigns c ON c.id = r.campaign_id "
                    "WHERE r.sent_at IS NULL AND r.attempts < 3 ORDER BY r.id LIMIT 50"
                ).fetchall()
            for r in rows:
                link = "%s/m/%s/public/c/%s" % (r["base_url"], SLUG, r["token"])
                try:
                    send_sms(r["phone"], render_message(r["message"], r["name"], link))
                    with db() as c:
                        c.execute("UPDATE recipients SET sent_at = ?, send_error = NULL, attempts = attempts + 1 "
                                  "WHERE id = ?", (int(time.time()), r["id"]))
                except Exception as e:  # noqa: BLE001 - l'erreur est conservée pour l'affichage
                    with db() as c:
                        c.execute("UPDATE recipients SET send_error = ?, attempts = attempts + 1 WHERE id = ?",
                                  (str(e)[:200], r["id"]))
                    log("sms_error", recipient=r["id"], error=str(e)[:200])
                time.sleep(1 / RATE)
            if not rows:
                time.sleep(2)
        except Exception as e:  # noqa: BLE001 - la boucle ne doit jamais s'arrêter
            log("sender_error", error=str(e)[:200])
            time.sleep(5)


# --- Pages -------------------------------------------------------------------

e = html.escape


def pct(part, total):
    return "–" if not total else "%d %%" % round(100 * part / total)


def date(ts):
    return time.strftime("%d/%m/%Y %H:%M", time.localtime(ts)) if ts else "–"


def page_list(who, campaigns, prefix):
    can_create = who["user"]["role"] == "admin"
    rows = "".join(
        "<tr><th scope=\"row\"><a href=\"%s/c/%d\">%s</a></th><td>%s</td><td>%s</td>"
        "<td class=\"num\">%d</td><td class=\"num\">%d</td><td class=\"num\">%s</td></tr>"
        % (prefix, c["id"], e(c["name"]), e(c["department"] or "Tous les services"), date(c["created_at"]),
           c["total"], c["sent"], pct(c["clicked"], c["sent"]))
        for c in campaigns
    )
    action = '<div class="row-actions"><a class="btn" href="%s/nouvelle">Nouvelle campagne</a></div>' % prefix \
        if can_create else ""
    body = (
        '<table class="table"><thead><tr><th scope="col">Campagne</th><th scope="col">Service visé</th>'
        '<th scope="col">Créée le</th><th scope="col" class="num">Cibles</th><th scope="col" class="num">Envoyés</th>'
        '<th scope="col" class="num">Clics</th></tr></thead><tbody>%s</tbody></table>' % rows
        if campaigns else
        '<div class="panel"><p><strong>Aucune campagne pour l\'instant.</strong></p>'
        '<p class="muted">Les destinataires sont les personnes dont le numéro de téléphone est renseigné '
        '(Administration → Utilisateurs, import CSV ou SCIM).</p></div>'
    )
    return (
        '<div class="page"><div class="page-head"><div><h1>Simulations par SMS</h1>'
        '<p class="muted">Des SMS piégés, adressés aux téléphones professionnels. Une personne qui clique '
        'apprend aussitôt que c\'était un exercice.</p></div>%s</div>'
        '<div class="table-wrap">%s</div></div>' % (action, body)
    )


def page_new(prefix, departments, courses, error="", form=None):
    form = form or {}
    message = form.get("message", DEFAULT_MESSAGE)
    dept_opts = '<option value="">Tous les services</option>' + "".join(
        '<option%s>%s</option>' % (" selected" if form.get("department") == d else "", e(d))
        for d in departments
    )
    course_opts = '<option value="">Aucun</option>' + "".join(
        '<option value="%s"%s>%s</option>' % (e(c["id"]), " selected" if form.get("course_id") == c["id"] else "",
                                             e(c["title"]))
        for c in courses
    )
    alert = '<div class="alert error" role="alert">%s</div>' % e(error) if error else ""
    return (
        '<div class="page"><h1>Nouvelle campagne SMS</h1>%s'
        '<form method="post" action="%s/nouvelle" class="panel form">'
        '<label>Nom de la campagne <input name="name" required maxlength="120" value="%s"></label>'
        '<label>Message <span class="small muted">{prenom} et {lien} sont remplacés pour chaque personne ; '
        '160 caractères tiennent dans un SMS.</span>'
        '<textarea name="message" required maxlength="400">%s</textarea></label>'
        '<label>Service visé <select name="department">%s</select></label>'
        '<label>Module assigné à qui clique <select name="course_id">%s</select></label>'
        '<p class="small muted">Les SMS partent dès la création, %s par seconde au plus. '
        'Prévenez vos représentants du personnel avant la première campagne.</p>'
        '<div class="actions"><button class="btn">Envoyer la campagne</button> '
        '<a class="btn ghost" href="%s/">Annuler</a></div></form></div>'
        % (alert, prefix, e(form.get("name", "")), e(message), dept_opts, course_opts, e("%g" % RATE), prefix)
    )


def page_detail(c, recipients, prefix):
    sent = sum(1 for r in recipients if r["sent_at"])
    clicked = sum(1 for r in recipients if r["clicked_at"])
    failed = sum(1 for r in recipients if r["send_error"] and not r["sent_at"])
    by_dept = {}
    for r in recipients:
        d = by_dept.setdefault(r["department"], [0, 0])
        d[0] += 1 if r["sent_at"] else 0
        d[1] += 1 if r["clicked_at"] else 0
    dept_rows = "".join(
        '<tr><th scope="row">%s</th><td class="num">%d</td><td class="num">%d</td><td class="num">%s</td></tr>'
        % (e(d), s, k, pct(k, s)) for d, (s, k) in sorted(by_dept.items())
    )
    people = "".join(
        '<tr><th scope="row">%s</th><td>%s</td><td>%s</td><td>%s</td></tr>'
        % (e(r["name"]), e(r["department"]),
           date(r["sent_at"]) if r["sent_at"] else ("Échec" if r["send_error"] else "En attente"),
           date(r["clicked_at"]) if r["clicked_at"] else "–")
        for r in recipients
    )
    course = ('<p>Module assigné en cas de clic : <strong>%s</strong>.</p>' % e(c["course_title"])
              if c["course_id"] else "")
    return (
        '<div class="page"><p><a href="%s/">← Simulations par SMS</a></p><h1>%s</h1>'
        '<div class="panel"><p class="muted">Message : « %s »</p>%s'
        '<p><strong>%d</strong> destinataire(s), <strong>%d</strong> SMS envoyé(s)%s, '
        '<strong>%d</strong> clic(s) (%s).</p></div>'
        '<h2>Par service</h2><div class="table-wrap"><table class="table"><thead><tr><th scope="col">Service</th>'
        '<th scope="col" class="num">Envoyés</th><th scope="col" class="num">Clics</th>'
        '<th scope="col" class="num">Taux</th></tr></thead><tbody>%s</tbody></table></div>'
        '<h2>Destinataires</h2><div class="table-wrap"><table class="table"><thead><tr><th scope="col">Personne</th>'
        '<th scope="col">Service</th><th scope="col">Envoi</th><th scope="col">Clic</th></tr></thead>'
        '<tbody>%s</tbody></table></div></div>'
        % (prefix, e(c["name"]), e(c["message"]), course, len(recipients), sent,
           ", %d en échec" % failed if failed else "", clicked, pct(clicked, sent), dept_rows, people)
    )


def page_landing(assigned):
    extra = ('<p>Un court module de formation vous a été assigné : retrouvez-le sur votre page d\'accueil.</p>'
             if assigned else "")
    return (
        '<div class="page"><div class="panel"><h1>C\'était un exercice</h1>'
        '<p>Ce SMS faisait partie d\'une simulation organisée par votre employeur. '
        'Aucune donnée n\'a été transmise et personne ne vous le reprochera.</p>%s'
        '<h2>Repérer un SMS piégé</h2><ul>'
        '<li>Un ton pressant : colis bloqué, amende, compte suspendu, remboursement.</li>'
        '<li>Un lien raccourci ou une adresse qui imite celle d\'une marque.</li>'
        '<li>Une demande de paiement, de code ou d\'identifiants.</li>'
        '</ul><p>En cas de doute, n\'ouvrez pas le lien : passez par l\'application ou le site officiel, '
        'et signalez le SMS au 33700.</p></div></div>' % extra
    )


# --- Serveur -----------------------------------------------------------------

class Handler(BaseHTTPRequestHandler):
    server_version = "VigieSMS/1"
    sys_version = ""

    def log_message(self, fmt, *args):
        pass

    def send(self, code, body="", ctype="text/plain; charset=utf-8", headers=(), fragment=False, title=None):
        data = body.encode() if isinstance(body, str) else body
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        if fragment:
            self.send_header("X-Vigie-Layout", "fragment")
            self.send_header("X-Vigie-Title", title or "Simulations par SMS")
        for k, v in headers:
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(data)

    def html(self, body, title=None, code=200):
        self.send(code, body, "text/html; charset=utf-8", fragment=True, title=title)

    def redirect(self, location):
        self.send(303, "", headers=[("Location", location)])

    @property
    def prefix(self):
        return self.headers.get("X-Forwarded-Prefix", "/m/%s" % SLUG)

    def identity(self, admin=False):
        who = verify_identity(self.headers.get("X-Vigie-Identity"))
        if not who:
            self.send(401, "Identité absente ou invalide.")
            return None
        role = who["user"]["role"]
        if role not in ("admin", "manager") or (admin and role != "admin"):
            self.send(403, "Accès réservé.")
            return None
        return who

    def base_url(self):
        base = self.headers.get("X-Vigie-Base-Url", "")
        return base.rstrip("/") if base.startswith(("http://", "https://")) else ""

    def read_body(self):
        length = int(self.headers.get("Content-Length") or 0)
        if length > MAX_BODY:
            raise ValueError("corps trop volumineux")
        return self.rfile.read(length).decode("utf-8", "replace")

    def do_HEAD(self):
        self.do_GET()

    def do_GET(self):
        path = urllib.parse.urlsplit(self.path).path
        if path == "/health":
            return self.send(200, "ok")
        if path.startswith("/public/c/"):
            return self.click(path[len("/public/c/"):])
        if path in ("/", ""):
            who = self.identity()
            if who:
                with db() as c:
                    rows = c.execute(
                        "SELECT c.*, count(r.id) AS total, count(r.sent_at) AS sent, count(r.clicked_at) AS clicked "
                        "FROM campaigns c LEFT JOIN recipients r ON r.campaign_id = c.id WHERE c.tenant = ? "
                        "GROUP BY c.id ORDER BY c.created_at DESC, c.id DESC",
                        (who["tenant"]["slug"],),
                    ).fetchall()
                self.html(page_list(who, rows, self.prefix))
            return None
        if path == "/nouvelle":
            who = self.identity(admin=True)
            if who:
                self.new_form(who)
            return None
        m = re.fullmatch(r"/c/(\d+)", path)
        if m:
            who = self.identity()
            if who:
                with db() as c:
                    camp = c.execute("SELECT * FROM campaigns WHERE id = ? AND tenant = ?",
                                     (int(m.group(1)), who["tenant"]["slug"])).fetchone()
                    if not camp:
                        return self.send(404, "Campagne introuvable.")
                    recipients = c.execute("SELECT * FROM recipients WHERE campaign_id = ? ORDER BY department, name",
                                           (camp["id"],)).fetchall()
                self.html(page_detail(camp, recipients, self.prefix), title=camp["name"])
            return None
        return self.send(404, "Page introuvable.")

    def do_POST(self):
        path = urllib.parse.urlsplit(self.path).path
        try:
            body = self.read_body()
        except ValueError:
            return self.send(413, "Requête trop volumineuse.")
        if path == "/vigie/events":
            if not verify_event(self.headers, body):
                return self.send(401, "Signature invalide.")
            event = json.loads(body or "{}")
            if event.get("type") == "user.erased":
                # Droit à l'effacement : numéro et résultats de la personne.
                with db() as c:
                    n = c.execute(
                        "DELETE FROM recipients WHERE user_id = ? AND campaign_id IN "
                        "(SELECT id FROM campaigns WHERE tenant = ?)",
                        (str(event.get("data", {}).get("user_id", "")), event.get("tenant", "")),
                    ).rowcount
                log("user_erased", tenant=event.get("tenant"), rows=n)
            return self.send(204)
        if path == "/nouvelle":
            who = self.identity(admin=True)
            if who:
                self.create(who, {k: v[0] for k, v in urllib.parse.parse_qs(body).items()})
            return None
        return self.send(404, "Page introuvable.")

    def catalog(self, who):
        tenant, base = who["tenant"]["slug"], self.base_url()
        users = [u for u in all_users(tenant, base) if u.get("active")]
        try:
            courses = api("GET", "/api/v1/courses", tenant, base)["data"]
        except urllib.error.HTTPError:
            courses = []  # module « formation » inactif dans l'espace
        return users, courses

    def new_form(self, who, error="", form=None):
        try:
            users, courses = self.catalog(who)
        except (urllib.error.URLError, KeyError, ValueError) as err:
            log("api_error", error=str(err)[:200])
            return self.html('<div class="page"><div class="alert error" role="alert">'
                             'Vigie ne répond pas : réessayez dans un instant.</div></div>', code=502)
        departments = sorted({u["department"] for u in users})
        with_phone = sum(1 for u in users if u.get("phone"))
        intro = ('<p class="muted">%d personne(s) ont un numéro de téléphone sur %d.</p>' % (with_phone, len(users)))
        page = page_new(self.prefix, departments, courses, error, form)
        return self.html(page.replace("</h1>", "</h1>" + intro, 1), title="Nouvelle campagne SMS")

    def create(self, who, form):
        name = form.get("name", "").strip()[:120]
        message = form.get("message", "").strip()[:400]
        department = form.get("department", "").strip() or None
        course_id = form.get("course_id", "").strip() or None
        base = self.base_url()
        if not name or "{lien}" not in message:
            return self.new_form(who, "Donnez un nom à la campagne et placez {lien} dans le message.", form)
        if not base:
            return self.new_form(who, "Adresse publique de l'espace inconnue.", form)
        try:
            users, courses = self.catalog(who)
        except (urllib.error.URLError, KeyError, ValueError):
            return self.new_form(who, "Vigie ne répond pas : réessayez dans un instant.", form)
        course_title = None
        if course_id:
            course = next((c for c in courses if c["id"] == course_id), None)
            if not course:
                return self.new_form(who, "Module inconnu.", form)
            course_title = course["title"]
        targets = [u for u in users if u.get("phone") and (department is None or u["department"] == department)]
        if not targets:
            return self.new_form(who, "Aucune personne de ce périmètre n'a de numéro de téléphone.", form)
        if len(targets) > MAX_RECIPIENTS:
            return self.new_form(who, "Une campagne est limitée à %d destinataires." % MAX_RECIPIENTS, form)
        with db() as c:
            cur = c.execute(
                "INSERT INTO campaigns (tenant, base_url, name, message, department, course_id, course_title, "
                "created_by, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                (who["tenant"]["slug"], base, name, message, department, course_id, course_title,
                 who["user"]["email"], int(time.time())),
            )
            cid = cur.lastrowid
            c.executemany(
                "INSERT INTO recipients (campaign_id, user_id, name, department, phone, token) VALUES (?, ?, ?, ?, ?, ?)",
                [(cid, u["id"], u["name"], u["department"], u["phone"], secrets.token_urlsafe(16)) for u in targets],
            )
        log("campaign_created", tenant=who["tenant"]["slug"], campaign=cid, recipients=len(targets),
            by=who["user"]["email"])
        return self.redirect("%s/c/%d" % (self.prefix, cid))

    def click(self, token):
        if not TOKEN_RE.match(token):
            return self.send(404, "Lien inconnu.")
        with db() as c:
            r = c.execute(
                "SELECT r.*, c.tenant, c.base_url, c.course_id FROM recipients r "
                "JOIN campaigns c ON c.id = r.campaign_id WHERE r.token = ?", (token,)
            ).fetchone()
            if not r:
                return self.send(404, "Lien inconnu.")
            if not r["clicked_at"]:
                c.execute("UPDATE recipients SET clicked_at = ? WHERE id = ?", (int(time.time()), r["id"]))
        assigned = bool(r["assigned"])
        if r["course_id"] and not assigned:
            try:
                api("POST", "/api/v1/assignments", r["tenant"], r["base_url"],
                    {"course_id": r["course_id"], "user_ids": [r["user_id"]], "days": 7})
                assigned = True
                with db() as c:
                    c.execute("UPDATE recipients SET assigned = 1 WHERE id = ?", (r["id"],))
            except (urllib.error.URLError, ValueError) as err:
                log("assign_error", recipient=r["id"], error=str(err)[:200])
        return self.html(page_landing(assigned), title="C'était un exercice")


def main():
    if len(SECRET) < 32:
        sys.exit("VIGIE_EXTENSION_SECRET : 32 caractères au moins requis")
    if PROVIDER not in ("log", "twilio", "brevo"):
        sys.exit("SMS_PROVIDER doit valoir log, twilio ou brevo")
    migrate()
    threading.Thread(target=sender_loop, daemon=True).start()
    log("start", port=PORT, provider=PROVIDER)
    ThreadingHTTPServer(("0.0.0.0", PORT), Handler).serve_forever()


if __name__ == "__main__":
    main()
