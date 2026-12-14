#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Vigie — satellite « Modules SCORM ».

Importe des paquets SCORM 1.2 et 2004 et les fait suivre aux collaborateurs.

Isolation : un paquet SCORM exécute son propre JavaScript. Il est donc servi
sur une **origine dédiée** (CONTENT_URL, deuxième port de ce service), jamais
sur celle de Vigie. Sur cette origine, une page d'enveloppe fournit l'API
SCORM (window.API, window.API_1484_11) au contenu et transmet les résultats à
la page de Vigie par postMessage ; la page de Vigie les relaie au satellite.
Les fichiers d'un paquet ne sont servis qu'avec un jeton de session valable
8 heures, propre à la personne.

Un module terminé est déclaré à Vigie (API /api/v1/external-completions) :
il apparaît dans la progression de la personne.

Configuration :
  PORT, CONTENT_PORT        ports de l'interface (8000) et du contenu (8001)
  CONTENT_URL               adresse publique de l'origine du contenu (https://scorm.exemple.fr)
  VIGIE_URL                 adresse interne de Vigie
  VIGIE_EXTENSION_SLUG      identifiant du satellite (scorm)
  VIGIE_EXTENSION_SECRET    secret partagé avec Vigie
  DATA_DIR                  paquets et base SQLite (/data)
  MAX_PACKAGE_MB            taille maximale d'un paquet (200)
"""
import base64
import email
import email.policy
import hashlib
import hmac
import html
import io
import json
import os
import posixpath
import re
import secrets
import shutil
import sqlite3
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(os.environ.get("PORT", "8000"))
# PUBLIC_PORT et PUBLIC_URL : noms fournis par le chart Helm (valeur public).
CONTENT_PORT = int(os.environ.get("CONTENT_PORT") or os.environ.get("PUBLIC_PORT") or "8001")
CONTENT_URL = (os.environ.get("CONTENT_URL") or os.environ.get("PUBLIC_URL") or "http://127.0.0.1:8001").rstrip("/")
VIGIE_URL = os.environ.get("VIGIE_URL", "http://127.0.0.1:8080").rstrip("/")
SLUG = os.environ.get("VIGIE_EXTENSION_SLUG", "scorm")
SECRET = os.environ.get("VIGIE_EXTENSION_SECRET", "")
DATA_DIR = os.environ.get("DATA_DIR", "/data")
MAX_PACKAGE = int(os.environ.get("MAX_PACKAGE_MB", "200")) * 1024 * 1024
MAX_UNPACKED = 4 * MAX_PACKAGE
MAX_FILES = 20000
SESSION_HOURS = 8
TOKEN_RE = re.compile(r"^[A-Za-z0-9_-]{20,64}$")
MIME = {
    ".html": "text/html; charset=utf-8", ".htm": "text/html; charset=utf-8", ".js": "text/javascript",
    ".css": "text/css", ".json": "application/json", ".xml": "application/xml", ".png": "image/png",
    ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".gif": "image/gif", ".svg": "image/svg+xml",
    ".webp": "image/webp", ".mp4": "video/mp4", ".webm": "video/webm", ".mp3": "audio/mpeg",
    ".wav": "audio/wav", ".ogg": "audio/ogg", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".vtt": "text/vtt", ".pdf": "application/pdf", ".txt": "text/plain; charset=utf-8",
    ".swf": "application/octet-stream",
}


def log(event, **fields):
    print(json.dumps({"event": event, **fields}, ensure_ascii=False), flush=True)


def db():
    conn = sqlite3.connect(os.path.join(DATA_DIR, "scorm.db"), timeout=10)
    conn.row_factory = sqlite3.Row
    return conn


def migrate():
    os.makedirs(os.path.join(DATA_DIR, "packages"), exist_ok=True)
    with db() as c:
        c.execute("PRAGMA journal_mode=WAL")
        c.executescript(
            """
            CREATE TABLE IF NOT EXISTS packages (
                id INTEGER PRIMARY KEY, tenant TEXT NOT NULL, title TEXT NOT NULL, version TEXT NOT NULL,
                launch TEXT NOT NULL, size INTEGER NOT NULL, created_by TEXT NOT NULL, created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS attempts (
                package_id INTEGER NOT NULL REFERENCES packages(id) ON DELETE CASCADE,
                user_id TEXT NOT NULL, tenant TEXT NOT NULL, name TEXT NOT NULL, department TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'not attempted', score REAL, cmi TEXT NOT NULL DEFAULT '{}',
                started_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, completed_at INTEGER,
                reported INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (package_id, user_id)
            );
            CREATE TABLE IF NOT EXISTS sessions (
                token TEXT PRIMARY KEY, package_id INTEGER NOT NULL, user_id TEXT NOT NULL, tenant TEXT NOT NULL,
                base_url TEXT NOT NULL, expires_at INTEGER NOT NULL
            );
            """
        )


# --- Contrat Vigie ------------------------------------------------------------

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


def api(method, path, tenant, base_url, payload=None):
    ts = int(time.time())
    nonce = secrets.token_urlsafe(18)  # usage unique : une signature interceptée ne se rejoue pas
    headers = {
        "Authorization": "Extension %s:%d:%s:%s" % (SLUG, ts, nonce, sign("%s:%s:%d:%s" % (SLUG, tenant, ts, nonce))),
        "Host": urllib.parse.urlsplit(base_url).netloc,
        "Accept": "application/json",
    }
    data = None
    if payload is not None:
        data = json.dumps(payload).encode()
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(VIGIE_URL + path, data=data, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=10) as r:
        return json.loads(r.read() or b"{}")


# --- Paquets --------------------------------------------------------------------

class PackageError(Exception):
    pass


def local(tag):
    return tag.rsplit("}", 1)[-1]


def parse_manifest(data):
    """(titre, version, page de lancement) d'un imsmanifest.xml."""
    if len(data) > 2 * 1024 * 1024 or b"<!ENTITY" in data:
        raise PackageError("imsmanifest.xml refusé (trop volumineux ou entités XML).")
    try:
        root = ET.fromstring(data)
    except ET.ParseError:
        raise PackageError("imsmanifest.xml illisible.")
    version = "1.2"
    for el in root.iter():
        text = (el.text or "") if local(el.tag) == "schemaversion" else ""
        if "2004" in text or "CAM 1.3" in text:
            version = "2004"
    resources = {}
    for el in root.iter():
        if local(el.tag) == "resource":
            resources[el.get("identifier")] = (el.get("href") or "", el.get("{http://www.w3.org/XML/1998/namespace}base") or "")
    orgs = [el for el in root.iter() if local(el.tag) == "organizations"]
    default = orgs[0].get("default") if orgs else None
    organization = None
    for el in root.iter():
        if local(el.tag) == "organization" and (organization is None or el.get("identifier") == default):
            organization = el
            if el.get("identifier") == default:
                break
    title, launch = None, None
    if organization is not None:
        for el in organization:
            if local(el.tag) == "title" and el.text:
                title = el.text.strip()
        for item in organization.iter():
            ref = item.get("identifierref")
            if local(item.tag) == "item" and ref in resources and resources[ref][0]:
                href, base = resources[ref]
                launch = posixpath.join(base, href) + (item.get("parameters") or "")
                break
    if not launch:
        raise PackageError("Aucune page de lancement dans imsmanifest.xml.")
    return (title or "Module SCORM")[:200], version, launch


def safe_name(name):
    name = name.replace("\\", "/")
    norm = posixpath.normpath(name)
    if name.startswith("/") or norm.startswith("..") or "/../" in "/" + norm + "/" or norm in (".", ""):
        return None
    return norm


def install(raw, tenant, by):
    try:
        z = zipfile.ZipFile(io.BytesIO(raw))
    except zipfile.BadZipFile:
        raise PackageError("Le fichier n'est pas une archive ZIP.")
    infos = z.infolist()
    if len(infos) > MAX_FILES:
        raise PackageError("Trop de fichiers dans le paquet.")
    if sum(i.file_size for i in infos) > MAX_UNPACKED:
        raise PackageError("Paquet trop volumineux une fois décompressé.")
    names = {i.filename: i for i in infos}
    if "imsmanifest.xml" not in names:
        raise PackageError("imsmanifest.xml absent : ce n'est pas un paquet SCORM.")
    title, version, launch = parse_manifest(z.read("imsmanifest.xml"))
    with db() as c:
        pid = c.execute(
            "INSERT INTO packages (tenant, title, version, launch, size, created_by, created_at) VALUES (?,?,?,?,?,?,?)",
            (tenant, title, version, launch, len(raw), by, int(time.time())),
        ).lastrowid
    root = os.path.join(DATA_DIR, "packages", str(pid))
    try:
        for info in infos:
            name = safe_name(info.filename)
            if name is None:
                raise PackageError("Chemin interdit dans l'archive : %s" % info.filename[:80])
            if info.is_dir():
                continue
            dest = os.path.join(root, *name.split("/"))
            os.makedirs(os.path.dirname(dest), exist_ok=True)
            with z.open(info) as src, open(dest, "wb") as out:
                shutil.copyfileobj(src, out)
    except Exception:
        shutil.rmtree(root, ignore_errors=True)
        with db() as c:
            c.execute("DELETE FROM packages WHERE id = ?", (pid,))
        raise
    return pid, title


# --- Suivi --------------------------------------------------------------------

def outcome(cmi):
    """(statut, score sur 100, terminé ?) à partir des données SCORM 1.2 ou 2004."""
    status = cmi.get("cmi.core.lesson_status") or cmi.get("cmi.success_status")
    if status in (None, "", "unknown"):
        status = cmi.get("cmi.completion_status") or "incomplete"
    done = status in ("passed", "completed") or cmi.get("cmi.completion_status") == "completed" and \
        cmi.get("cmi.success_status") != "failed"
    score = None
    try:
        if cmi.get("cmi.score.scaled") not in (None, ""):
            score = float(cmi["cmi.score.scaled"]) * 100
        else:
            raw = cmi.get("cmi.core.score.raw", cmi.get("cmi.score.raw"))
            top = cmi.get("cmi.core.score.max", cmi.get("cmi.score.max")) or "100"
            if raw not in (None, ""):
                score = float(raw) * 100 / (float(top) or 100)
    except ValueError:
        score = None
    if score is not None:
        score = max(0.0, min(100.0, score))
    return status[:30], score, bool(done)


def report_completion(row, package_title, base_url):
    try:
        api("POST", "/api/v1/external-completions", row["tenant"], base_url, {
            "user_id": row["user_id"], "source": "scorm", "reference": str(row["package_id"]),
            "title": package_title, "score": row["score"],
        })
        with db() as c:
            c.execute("UPDATE attempts SET reported = 1 WHERE package_id = ? AND user_id = ?",
                      (row["package_id"], row["user_id"]))
    except (urllib.error.URLError, ValueError) as err:
        log("report_error", error=str(err)[:200])


# --- Pages --------------------------------------------------------------------

e = html.escape
STATUS_LABEL = {"passed": "Réussi", "completed": "Terminé", "failed": "Échoué", "incomplete": "En cours",
                "browsed": "Parcouru", "not attempted": "À faire"}


def page_list(who, packages, prefix, error=""):
    is_admin = who["user"]["role"] == "admin"
    is_manager = who["user"]["role"] in ("admin", "manager")
    rows = "".join(
        '<tr><th scope="row">%s</th><td>%s</td><td><a class="btn" href="%s/play/%d">%s</a>%s</td></tr>'
        % (e(p["title"]), e(STATUS_LABEL.get(p["status"] or "not attempted", p["status"] or "À faire")),
           prefix, p["id"], "Reprendre" if p["status"] else "Commencer",
           (' <form method="post" action="%s/delete/%d" class="inline"><button class="link danger">Supprimer</button>'
            '</form>' % (prefix, p["id"])) if is_admin else "")
        for p in packages
    )
    table = ('<div class="table-wrap"><table class="table"><thead><tr><th scope="col">Module</th>'
             '<th scope="col">Mon statut</th><th scope="col"><span class="skip">Action</span></th></tr></thead>'
             '<tbody>%s</tbody></table></div>' % rows) if packages else \
        '<div class="panel"><p><strong>Aucun module SCORM pour l\'instant.</strong></p></div>'
    upload = (
        '<form method="post" action="%s/upload" enctype="multipart/form-data" class="panel form section">'
        '<h2>Importer un paquet SCORM</h2><p class="small muted">Archive ZIP SCORM 1.2 ou 2004 '
        '(avec imsmanifest.xml), %d Mo au plus.</p>'
        '<label>Paquet <input type="file" name="package" accept=".zip,application/zip" required></label>'
        '<div class="actions"><button class="btn">Importer</button></div></form>' % (prefix, MAX_PACKAGE // 1048576)
    ) if is_admin else ""
    report = ('<a class="btn ghost" href="%s/suivi">Suivi par service</a>' % prefix) if is_manager else ""
    alert = '<div class="alert error" role="alert">%s</div>' % e(error) if error else ""
    return ('<div class="page"><div class="page-head"><div><h1>Modules SCORM</h1><p class="muted">Modules de '
            'formation importés par votre organisation. Votre avancement est enregistré : vous pouvez '
            'reprendre plus tard.</p></div><div class="row-actions">%s</div></div>%s%s%s</div>'
            % (report, alert, table, upload))


def page_play(pkg, token):
    return ('<div class="page scorm-player" id="scorm" data-content-origin="%s" data-token="%s">'
            '<p><a href="../">← Modules SCORM</a></p><h1>%s</h1>'
            '<iframe class="scorm-frame" src="%s/run/%s/" title="%s" allow="fullscreen; autoplay"></iframe>'
            '<p class="small muted" id="scorm-state" role="status">Votre avancement est enregistré automatiquement.</p>'
            '<script src="../static/player.js"></script></div>'
            % (e(CONTENT_URL), e(token), e(pkg["title"]), e(CONTENT_URL), e(token), e(pkg["title"])))


def page_report(rows, prefix):
    by = {}
    for r in rows:
        k = (r["title"], r["department"])
        d = by.setdefault(k, [0, 0])
        d[0] += 1
        d[1] += 1 if r["completed_at"] else 0
    body = "".join(
        '<tr><th scope="row">%s</th><td>%s</td><td class="num">%d</td><td class="num">%d</td></tr>'
        % (e(t), e(d), n, k) for (t, d), (n, k) in sorted(by.items())
    ) or '<tr><td colspan="4">Aucune tentative pour l\'instant.</td></tr>'
    return ('<div class="page"><p><a href="%s/">← Modules SCORM</a></p><h1>Suivi des modules SCORM</h1>'
            '<div class="table-wrap"><table class="table"><thead><tr><th scope="col">Module</th><th scope="col">'
            'Service</th><th scope="col" class="num">Commencés</th><th scope="col" class="num">Terminés</th></tr>'
            '</thead><tbody>%s</tbody></table></div></div>' % (prefix, body))


PLAYER_JS = r"""// Page de Vigie : relaie les résultats du contenu SCORM (autre origine) au satellite.
(function () {
  "use strict";
  var box = document.getElementById("scorm");
  if (!box) { return; }
  var origin = box.getAttribute("data-content-origin");
  var token = box.getAttribute("data-token");
  var state = document.getElementById("scorm-state");
  window.addEventListener("message", function (ev) {
    if (ev.origin !== origin || !ev.data || ev.data.type !== "vigie-scorm" || ev.data.token !== token) { return; }
    fetch("../api/commit", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      credentials: "same-origin",
      body: JSON.stringify({ token: token, cmi: ev.data.cmi })
    }).then(function (r) { return r.json(); }).then(function (d) {
      if (state && d.message) { state.textContent = d.message; }
    }).catch(function () {
      if (state) { state.textContent = "Avancement non enregistré : vérifiez votre connexion."; }
    });
  });
})();
"""

SHIM_JS = r"""// Origine du contenu : API SCORM 1.2 et 2004 pour le paquet, résultats envoyés à Vigie.
(function () {
  "use strict";
  var cfg = JSON.parse(document.getElementById("vigie-state").textContent);
  var cmi = cfg.cmi || {};
  var last = "0", dirty = false, finished = false;
  function send() {
    if (!dirty) { return "true"; }
    dirty = false;
    window.parent.postMessage({ type: "vigie-scorm", token: cfg.token, cmi: cmi }, cfg.parent);
    return "true";
  }
  function get(k) {
    last = "0";
    if (k === "cmi.core._children") { return "student_id,student_name,lesson_location,credit,lesson_status,entry,score,total_time,exit,session_time"; }
    if (k === "cmi.core.student_id" || k === "cmi.learner_id") { return cfg.learner_id; }
    if (k === "cmi.core.student_name" || k === "cmi.learner_name") { return cfg.learner_name; }
    if (k === "cmi.core.entry" || k === "cmi.entry") { return cmi["cmi.suspend_data"] ? "resume" : "ab-initio"; }
    if (k === "cmi.core.credit" || k === "cmi.credit") { return "credit"; }
    if (k === "cmi.mode" || k === "cmi.core.lesson_mode") { return "normal"; }
    if (k === "cmi.core.lesson_status" && !cmi[k]) { return "not attempted"; }
    if (k === "cmi.completion_status" && !cmi[k]) { return "unknown"; }
    if (k === "cmi.success_status" && !cmi[k]) { return "unknown"; }
    return Object.prototype.hasOwnProperty.call(cmi, k) ? String(cmi[k]) : "";
  }
  function set(k, v) {
    if (typeof k !== "string" || k.indexOf("cmi.") !== 0 || String(v).length > 65000) { last = "405"; return "false"; }
    cmi[k] = String(v); dirty = true; last = "0"; return "true";
  }
  function finish() { if (!finished) { finished = true; dirty = true; send(); } return "true"; }
  var common = {
    GetLastError: function () { return last; },
    GetErrorString: function () { return last === "0" ? "" : "Erreur"; },
    GetDiagnostic: function () { return ""; }
  };
  window.API = {
    LMSInitialize: function () { return "true"; }, LMSFinish: finish,
    LMSGetValue: get, LMSSetValue: set, LMSCommit: send,
    LMSGetLastError: common.GetLastError, LMSGetErrorString: common.GetErrorString, LMSGetDiagnostic: common.GetDiagnostic
  };
  window.API_1484_11 = {
    Initialize: function () { return "true"; }, Terminate: finish,
    GetValue: get, SetValue: set, Commit: send,
    GetLastError: common.GetLastError, GetErrorString: common.GetErrorString, GetDiagnostic: common.GetDiagnostic
  };
  setInterval(send, 30000);
  window.addEventListener("pagehide", function () { dirty = true; send(); });
  var frame = document.getElementById("sco");
  frame.src = cfg.launch;
})();
"""


# --- Serveur de l'interface (derrière la passerelle de Vigie) -----------------------------

class Base(BaseHTTPRequestHandler):
    server_version = "VigieSCORM/1"
    sys_version = ""

    def log_message(self, fmt, *args):
        pass

    def send(self, code, body=b"", ctype="text/plain; charset=utf-8", headers=()):
        data = body.encode() if isinstance(body, str) else body
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        for k, v in headers:
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(data)


class Ui(Base):
    def html(self, body, title="Modules SCORM", code=200):
        self.send(code, body, "text/html; charset=utf-8",
                  [("X-Vigie-Layout", "fragment"), ("X-Vigie-Title", title), ("Cache-Control", "no-store")])

    def jsonr(self, code, obj):
        self.send(code, json.dumps(obj), "application/json", [("Cache-Control", "no-store")])

    @property
    def prefix(self):
        return self.headers.get("X-Forwarded-Prefix", "/m/%s" % SLUG)

    def identity(self, roles=("admin", "manager", "learner")):
        who = verify_identity(self.headers.get("X-Vigie-Identity"))
        if not who:
            self.send(401, "Identité absente ou invalide.")
            return None
        if who["user"]["role"] not in roles:
            self.send(403, "Accès réservé.")
            return None
        return who

    def read_body(self, limit):
        length = int(self.headers.get("Content-Length") or 0)
        if length > limit:
            raise ValueError("trop volumineux")
        return self.rfile.read(length)

    def listing(self, who, error=""):
        with db() as c:
            rows = c.execute(
                "SELECT p.id, p.title, a.status FROM packages p LEFT JOIN attempts a "
                "ON a.package_id = p.id AND a.user_id = ? WHERE p.tenant = ? ORDER BY p.title",
                (who["user"]["id"], who["tenant"]["slug"]),
            ).fetchall()
        self.html(page_list(who, rows, self.prefix, error), code=400 if error else 200)

    def do_GET(self):
        path = urllib.parse.urlsplit(self.path).path
        if path == "/health":
            return self.send(200, "ok")
        if path == "/static/player.js":
            return self.send(200, PLAYER_JS, "text/javascript", [("Cache-Control", "max-age=300")])
        who = self.identity()
        if not who:
            return None
        tenant = who["tenant"]["slug"]
        if path in ("/", ""):
            return self.listing(who)
        if path == "/suivi":
            if who["user"]["role"] not in ("admin", "manager"):
                return self.send(403, "Accès réservé.")
            with db() as c:
                rows = c.execute(
                    "SELECT p.title, a.department, a.completed_at FROM attempts a JOIN packages p ON p.id = a.package_id "
                    "WHERE a.tenant = ?", (tenant,)).fetchall()
            return self.html(page_report(rows, self.prefix), "Suivi des modules SCORM")
        m = re.fullmatch(r"/play/(\d+)", path)
        if m:
            with db() as c:
                pkg = c.execute("SELECT * FROM packages WHERE id = ? AND tenant = ?",
                                (int(m.group(1)), tenant)).fetchone()
                if not pkg:
                    return self.send(404, "Module introuvable.")
                token = secrets.token_urlsafe(24)
                now = int(time.time())
                c.execute("DELETE FROM sessions WHERE expires_at < ?", (now,))
                c.execute("INSERT INTO sessions (token, package_id, user_id, tenant, base_url, expires_at) "
                          "VALUES (?,?,?,?,?,?)", (token, pkg["id"], who["user"]["id"], tenant,
                                                   self.headers.get("X-Vigie-Base-Url", ""),
                                                   now + SESSION_HOURS * 3600))
                c.execute("INSERT OR IGNORE INTO attempts (package_id, user_id, tenant, name, department, "
                          "started_at, updated_at) VALUES (?,?,?,?,?,?,?)",
                          (pkg["id"], who["user"]["id"], tenant, who["user"]["name"],
                           who["user"]["department"], now, now))
            return self.html(page_play(pkg, token), pkg["title"])
        return self.send(404, "Page introuvable.")

    def do_POST(self):
        path = urllib.parse.urlsplit(self.path).path
        if path == "/vigie/events":
            body = self.read_body(1024 * 1024).decode("utf-8", "replace")
            if not verify_event(self.headers, body):
                return self.send(401)
            event = json.loads(body or "{}")
            if event.get("type") == "user.erased":
                uid, tenant = str(event.get("data", {}).get("user_id", "")), event.get("tenant", "")
                with db() as c:
                    c.execute("DELETE FROM attempts WHERE user_id = ? AND tenant = ?", (uid, tenant))
                    c.execute("DELETE FROM sessions WHERE user_id = ? AND tenant = ?", (uid, tenant))
                log("user_erased", tenant=tenant)
            return self.send(204)
        if path == "/upload":
            who = self.identity(("admin",))
            if not who:
                return None
            try:
                raw = self.read_body(MAX_PACKAGE + 1024 * 1024)
            except ValueError:
                return self.listing(who, "Paquet trop volumineux.")
            ctype = self.headers.get("Content-Type", "")
            msg = email.message_from_bytes(
                b"Content-Type: " + ctype.encode() + b"\r\n\r\n" + raw, policy=email.policy.HTTP)
            data = None
            for part in msg.iter_parts() if msg.is_multipart() else []:
                if part.get_param("name", header="content-disposition") == "package":
                    data = part.get_payload(decode=True)
            if not data:
                return self.listing(who, "Choisissez un fichier ZIP.")
            try:
                pid, title = install(data, who["tenant"]["slug"], who["user"]["email"])
            except PackageError as err:
                return self.listing(who, str(err))
            log("package_installed", tenant=who["tenant"]["slug"], package=pid, by=who["user"]["email"])
            return self.send(303, "", headers=[("Location", self.prefix + "/")])
        m = re.fullmatch(r"/delete/(\d+)", path)
        if m:
            who = self.identity(("admin",))
            if not who:
                return None
            with db() as c:
                n = c.execute("DELETE FROM packages WHERE id = ? AND tenant = ?",
                              (int(m.group(1)), who["tenant"]["slug"])).rowcount
                c.execute("DELETE FROM attempts WHERE package_id = ?", (int(m.group(1)),))
                c.execute("DELETE FROM sessions WHERE package_id = ?", (int(m.group(1)),))
            if n:
                shutil.rmtree(os.path.join(DATA_DIR, "packages", m.group(1)), ignore_errors=True)
            return self.send(303, "", headers=[("Location", self.prefix + "/")])
        if path == "/api/commit":
            who = self.identity()
            if not who:
                return None
            try:
                body = json.loads(self.read_body(256 * 1024) or b"{}")
            except ValueError:
                return self.jsonr(400, {"message": "Requête invalide."})
            token, cmi = body.get("token", ""), body.get("cmi")
            if not isinstance(cmi, dict) or not TOKEN_RE.match(str(token)):
                return self.jsonr(400, {"message": "Requête invalide."})
            cmi = {str(k)[:255]: str(v)[:65000] for k, v in list(cmi.items())[:500] if str(k).startswith("cmi.")}
            with db() as c:
                s = c.execute("SELECT * FROM sessions WHERE token = ? AND expires_at > ?",
                              (token, int(time.time()))).fetchone()
                if not s or s["user_id"] != who["user"]["id"] or s["tenant"] != who["tenant"]["slug"]:
                    return self.jsonr(403, {"message": "Session expirée : relancez le module."})
                status, score, done = outcome(cmi)
                now = int(time.time())
                c.execute(
                    "UPDATE attempts SET cmi = ?, status = ?, score = COALESCE(?, score), updated_at = ?, "
                    "completed_at = CASE WHEN ? AND completed_at IS NULL THEN ? ELSE completed_at END "
                    "WHERE package_id = ? AND user_id = ?",
                    (json.dumps(cmi), status, score, now, done, now, s["package_id"], s["user_id"]))
                row = c.execute("SELECT a.*, p.title FROM attempts a JOIN packages p ON p.id = a.package_id "
                                "WHERE a.package_id = ? AND a.user_id = ?", (s["package_id"], s["user_id"])).fetchone()
            if row["completed_at"] and not row["reported"]:
                report_completion(row, row["title"], s["base_url"])
            return self.jsonr(200, {"message": "Module terminé : bravo !" if row["completed_at"]
                                    else "Avancement enregistré.", "status": status})
        return self.send(404, "Page introuvable.")


# --- Serveur du contenu (origine isolée) -----------------------------------------------

CONTENT_CSP = ("default-src 'self' 'unsafe-inline' 'unsafe-eval' data: blob:; "
               "connect-src 'self'; form-action 'self'; base-uri 'self'; frame-ancestors 'self' %s")


class Content(Base):
    def session(self, token):
        if not TOKEN_RE.match(token):
            return None
        with db() as c:
            return c.execute(
                "SELECT s.*, p.launch, a.cmi, a.name FROM sessions s JOIN packages p ON p.id = s.package_id "
                "LEFT JOIN attempts a ON a.package_id = s.package_id AND a.user_id = s.user_id "
                "WHERE s.token = ? AND s.expires_at > ?", (token, int(time.time()))).fetchone()

    def do_GET(self):
        path = urllib.parse.unquote(urllib.parse.urlsplit(self.path).path)
        # Vigie se sert avec Cross-Origin-Embedder-Policy : un document qu'il
        # affiche en cadre doit l'adopter aussi.
        common = [("Referrer-Policy", "no-referrer"), ("X-Content-Type-Options", "nosniff"),
                  ("Cache-Control", "private, no-store"),
                  ("Cross-Origin-Embedder-Policy", "credentialless"),
                  ("Cross-Origin-Resource-Policy", "cross-origin")]
        if path == "/health":
            return self.send(200, "ok")
        if path == "/shim.js":
            return self.send(200, SHIM_JS, "text/javascript", common)
        m = re.fullmatch(r"/run/([A-Za-z0-9_-]+)/(.*)", path)
        if not m:
            return self.send(404, "Introuvable.", headers=common)
        s = self.session(m.group(1))
        if not s:
            return self.send(403, "Session expirée : relancez le module depuis Vigie.", headers=common)
        rest = m.group(2)
        # frame-ancestors porte sur toute la chaîne : la page de Vigie en fait partie.
        parent = urllib.parse.urlsplit(s["base_url"])
        parent_origin = "%s://%s" % (parent.scheme, parent.netloc)
        if rest == "":
            state = json.dumps({
                "token": m.group(1), "parent": parent_origin, "launch": "pkg/" + s["launch"],
                "learner_id": s["user_id"], "learner_name": s["name"] or "", "cmi": json.loads(s["cmi"] or "{}"),
            }).replace("<", "\\u003c")
            page = ('<!doctype html><html lang="fr"><head><meta charset="utf-8"><title>Module</title>'
                    '<style>html,body,iframe{margin:0;border:0;width:100%%;height:100%%}</style></head><body>'
                    '<script type="application/json" id="vigie-state">%s</script>'
                    '<iframe id="sco" title="Module"></iframe><script src="/shim.js"></script></body></html>' % state)
            csp = ("default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; frame-src 'self'; "
                   "base-uri 'none'; frame-ancestors %s" % parent_origin)
            return self.send(200, page, "text/html; charset=utf-8", common + [("Content-Security-Policy", csp)])
        if not rest.startswith("pkg/"):
            return self.send(404, "Introuvable.", headers=common)
        name = safe_name(rest[4:])
        if name is None:
            return self.send(404, "Introuvable.", headers=common)
        root = os.path.realpath(os.path.join(DATA_DIR, "packages", str(s["package_id"])))
        file = os.path.realpath(os.path.join(root, *name.split("/")))
        if not file.startswith(root + os.sep) or not os.path.isfile(file):
            return self.send(404, "Introuvable.", headers=common)
        ext = os.path.splitext(file)[1].lower()
        with open(file, "rb") as f:
            data = f.read()
        return self.send(200, data, MIME.get(ext, "application/octet-stream"),
                         common + [("Content-Security-Policy", CONTENT_CSP % parent_origin)])


def main():
    if len(SECRET) < 32:
        sys.exit("VIGIE_EXTENSION_SECRET : 32 caractères au moins requis")
    migrate()
    log("start", port=PORT, content_port=CONTENT_PORT, content_url=CONTENT_URL)
    threading.Thread(target=ThreadingHTTPServer(("0.0.0.0", CONTENT_PORT), Content).serve_forever,
                     daemon=True).start()
    ThreadingHTTPServer(("0.0.0.0", PORT), Ui).serve_forever()


if __name__ == "__main__":
    main()
