#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Vigie — satellite « Synchronisation LDAP » (Active Directory, OpenLDAP).

Pont LDAP → SCIM : à intervalle régulier, le satellite lit l'annuaire de
chaque espace et pousse comptes et groupes par l'API SCIM de Vigie (avec sa
signature de satellite). Les associations groupe → rôle et service de Vigie
s'appliquent donc aussi aux groupes LDAP.

- Comptes : adresse, nom, service, téléphone ; identifiant externe
  « ldap:<identifiant> ». Un compte synchronisé qui disparaît de l'annuaire
  (ou du filtre) est désactivé dans Vigie ; les autres comptes ne sont jamais
  touchés.
- Groupes : ceux de memberOf, si l'option est cochée.
- Connexion chiffrée : ldaps:// ou StartTLS, certificat vérifié (autorité
  personnalisée possible). Le mot de passe de liaison est chiffré au repos.

Configuration :
  PORT, VIGIE_URL, VIGIE_EXTENSION_SLUG (ldap), VIGIE_EXTENSION_SECRET, DATA_DIR
  LDAP_ALLOWED_HOSTS   hôtes LDAP autorisés (suffixes séparés par des virgules) ;
                       vide : tous (l'annuaire est souvent sur un réseau privé)
  LDAP_MOCK_FILE       annuaire simulé (JSON), pour les tests
"""
import base64
import hashlib
import hmac
import html
import json
import os
import secrets
import sqlite3
import ssl
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import ldap3

PORT = int(os.environ.get("PORT", "8000"))
VIGIE_URL = os.environ.get("VIGIE_URL", "http://127.0.0.1:8080").rstrip("/")
SLUG = os.environ.get("VIGIE_EXTENSION_SLUG", "ldap")
SECRET = os.environ.get("VIGIE_EXTENSION_SECRET", "")
DATA_DIR = os.environ.get("DATA_DIR", "/data")
ALLOWED = [h.strip().lower() for h in os.environ.get("LDAP_ALLOWED_HOSTS", "").split(",") if h.strip()]
MOCK = os.environ.get("LDAP_MOCK_FILE", "")
MAX_ENTRIES = 50000
LOCK = threading.Lock()

DEFAULTS = {
    "user_filter": "(&(objectClass=person)(mail=*))",
    "attr_id": "entryUUID", "attr_email": "mail", "attr_name": "displayName",
    "attr_department": "department", "attr_phone": "mobile",
}


def log(event, **fields):
    print(json.dumps({"event": event, **fields}, ensure_ascii=False), flush=True)


# --- Chiffrement du mot de passe de liaison ----------------------------------------
# HMAC-SHA256 en mode compteur (flux) puis HMAC-SHA256 sur nonce‖chiffré
# (chiffrer-puis-MAC), clés dérivées du secret du satellite.

def _key(label):
    return hmac.new(SECRET.encode(), label, hashlib.sha256).digest()


def seal(plain):
    nonce = secrets.token_bytes(16)
    data = plain.encode()
    stream = b"".join(hmac.new(_key(b"ldap-enc"), nonce + i.to_bytes(4, "big"), hashlib.sha256).digest()
                      for i in range((len(data) + 31) // 32))
    ct = bytes(a ^ b for a, b in zip(data, stream))
    tag = hmac.new(_key(b"ldap-mac"), nonce + ct, hashlib.sha256).digest()
    return base64.b64encode(nonce + ct + tag).decode()


def unseal(sealed):
    raw = base64.b64decode(sealed)
    nonce, ct, tag = raw[:16], raw[16:-32], raw[-32:]
    if not hmac.compare_digest(tag, hmac.new(_key(b"ldap-mac"), nonce + ct, hashlib.sha256).digest()):
        raise ValueError("mot de passe chiffré altéré")
    stream = b"".join(hmac.new(_key(b"ldap-enc"), nonce + i.to_bytes(4, "big"), hashlib.sha256).digest()
                      for i in range((len(ct) + 31) // 32))
    return bytes(a ^ b for a, b in zip(ct, stream)).decode()


# --- Stockage ---------------------------------------------------------------------

def db():
    conn = sqlite3.connect(os.path.join(DATA_DIR, "ldap.db"), timeout=10)
    conn.row_factory = sqlite3.Row
    return conn


def migrate():
    os.makedirs(DATA_DIR, exist_ok=True)
    with db() as c:
        c.execute("""CREATE TABLE IF NOT EXISTS settings (
            tenant TEXT PRIMARY KEY, url TEXT NOT NULL, bind_dn TEXT NOT NULL, password TEXT NOT NULL,
            base_dn TEXT NOT NULL, user_filter TEXT NOT NULL, attr_id TEXT NOT NULL, attr_email TEXT NOT NULL,
            attr_name TEXT NOT NULL, attr_department TEXT NOT NULL, attr_phone TEXT NOT NULL,
            sync_groups INTEGER NOT NULL, ca_pem TEXT NOT NULL DEFAULT '', interval_minutes INTEGER NOT NULL,
            base_url TEXT NOT NULL, last_run INTEGER NOT NULL DEFAULT 0, last_result TEXT NOT NULL DEFAULT '')""")


# --- Contrat Vigie ------------------------------------------------------------------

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


def scim(method, path, tenant, base_url, payload=None):
    """Appel SCIM de Vigie ; renvoie (statut, corps JSON)."""
    ts = int(time.time())
    nonce = secrets.token_urlsafe(18)  # usage unique : une signature interceptée ne se rejoue pas
    headers = {
        "Authorization": "Extension %s:%d:%s:%s" % (SLUG, ts, nonce, sign("%s:%s:%d:%s" % (SLUG, tenant, ts, nonce))),
        "Host": urllib.parse.urlsplit(base_url).netloc,
        "Accept": "application/scim+json",
    }
    data = None
    if payload is not None:
        data = json.dumps(payload).encode()
        headers["Content-Type"] = "application/scim+json"
    req = urllib.request.Request(VIGIE_URL + "/scim/v2" + path, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=20) as r:
            return r.status, json.loads(r.read() or b"{}")
    except urllib.error.HTTPError as e:
        try:
            return e.code, json.loads(e.read() or b"{}")
        except ValueError:
            return e.code, {}


def q(value):
    return urllib.parse.quote('"%s"' % value.replace('"', '\\"'))


# --- Annuaire -----------------------------------------------------------------------

def check_host(url):
    p = urllib.parse.urlsplit(url)
    if p.scheme not in ("ldaps", "ldap"):
        return "Adresse : ldaps:// ou ldap:// (StartTLS) attendu."
    host = (p.hostname or "").lower()
    if not host:
        return "Adresse : hôte manquant."
    if ALLOWED and not any(host == a or host.endswith("." + a) for a in ALLOWED):
        return "Cet annuaire n'est pas autorisé par l'opérateur (LDAP_ALLOWED_HOSTS)."
    return None


def connect(cfg, password):
    if MOCK:
        server = ldap3.Server("mock")
        conn = ldap3.Connection(server, user=cfg["bind_dn"], password=password, client_strategy=ldap3.MOCK_SYNC)
        with open(MOCK, encoding="utf-8") as f:
            for entry in json.load(f)["entries"]:
                conn.strategy.add_entry(entry["dn"], entry["attributes"])
        if not conn.bind():
            raise RuntimeError("liaison refusée (identifiant ou mot de passe)")
        return conn
    p = urllib.parse.urlsplit(cfg["url"])
    ca_file = None
    if cfg["ca_pem"].strip():
        tmp = tempfile.NamedTemporaryFile("w", suffix=".pem", delete=False, dir=DATA_DIR)
        tmp.write(cfg["ca_pem"])
        tmp.close()
        ca_file = tmp.name
    tls = ldap3.Tls(validate=ssl.CERT_REQUIRED, version=ssl.PROTOCOL_TLS_CLIENT, ca_certs_file=ca_file)
    server = ldap3.Server(p.hostname, port=p.port, use_ssl=p.scheme == "ldaps", tls=tls, connect_timeout=10)
    conn = ldap3.Connection(server, user=cfg["bind_dn"], password=password, receive_timeout=30, read_only=True)
    if p.scheme == "ldap":
        conn.open()
        if not conn.start_tls():
            raise RuntimeError("StartTLS refusé par l'annuaire")
    if not conn.bind():
        raise RuntimeError("liaison refusée : %s" % conn.result.get("description", "?"))
    if ca_file:
        os.unlink(ca_file)
    return conn


def first(entry, attr):
    v = entry.get(attr)
    if isinstance(v, list):
        v = v[0] if v else None
    if isinstance(v, bytes):
        v = v.hex()
    return str(v).strip() if v not in (None, "") else ""


def read_directory(cfg):
    conn = connect(cfg, unseal(cfg["password"]))
    attrs = [cfg[k] for k in ("attr_id", "attr_email", "attr_name", "attr_department", "attr_phone")]
    if cfg["sync_groups"]:
        attrs.append("memberOf")
    people = []
    if MOCK:
        conn.search(cfg["base_dn"], cfg["user_filter"], attributes=attrs)
        results = [{"attributes": e.entry_attributes_as_dict, "dn": e.entry_dn} for e in conn.entries]
    else:
        results = conn.extend.standard.paged_search(cfg["base_dn"], cfg["user_filter"], attributes=attrs,
                                                    paged_size=500, generator=True)
    for r in results:
        a = r.get("attributes") or {}
        email = first(a, cfg["attr_email"]).lower()
        ident = first(a, cfg["attr_id"]) or r.get("dn", "")
        if not email or "@" not in email:
            continue
        groups = []
        for dn in a.get("memberOf") or []:
            cn = str(dn).split(",")[0]
            if cn.lower().startswith("cn="):
                groups.append(cn[3:][:200])
        people.append({"id": "ldap:" + ident[:200], "email": email, "name": first(a, cfg["attr_name"]) or email,
                       "department": first(a, cfg["attr_department"]), "phone": first(a, cfg["attr_phone"]),
                       "groups": groups})
        if len(people) >= MAX_ENTRIES:
            break
    conn.unbind()
    return people


def sync(cfg):
    tenant, base = cfg["tenant"], cfg["base_url"]
    stats = {"created": 0, "updated": 0, "deactivated": 0, "groups": 0, "errors": []}
    people = read_directory(cfg)
    ids = {}
    for p in people:
        resource = {
            "schemas": ["urn:ietf:params:scim:schemas:core:2.0:User",
                        "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User"],
            "userName": p["email"], "externalId": p["id"], "displayName": p["name"], "active": True,
            "emails": [{"value": p["email"], "primary": True}],
            "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User": {"department": p["department"] or None},
        }
        if p["phone"]:
            resource["phoneNumbers"] = [{"value": p["phone"], "type": "mobile"}]
        status, found = scim("GET", "/Users?filter=userName%20eq%20" + q(p["email"]), tenant, base)
        existing = (found.get("Resources") or [None])[0] if status == 200 else None
        if existing:
            status, body = scim("PUT", "/Users/" + existing["id"], tenant, base, resource)
            ok, key = status == 200, "updated"
        else:
            status, body = scim("POST", "/Users", tenant, base, resource)
            ok, key = status == 201, "created"
        if ok:
            stats[key] += 1
            ids[p["email"]] = body.get("id") or (existing or {}).get("id")
        else:
            stats["errors"].append("%s : %s" % (p["email"], body.get("detail", status)))
    # Comptes synchronisés absents de l'annuaire : désactivés.
    seen = {p["id"] for p in people}
    start = 1
    while True:
        status, page = scim("GET", "/Users?startIndex=%d&count=200" % start, tenant, base)
        resources = page.get("Resources") or [] if status == 200 else []
        for r in resources:
            ext = r.get("externalId") or ""
            if ext.startswith("ldap:") and ext not in seen and r.get("active"):
                st, _ = scim("PATCH", "/Users/" + r["id"], tenant, base, {
                    "schemas": ["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
                    "Operations": [{"op": "replace", "path": "active", "value": False}]})
                stats["deactivated"] += 1 if st == 200 else 0
        if len(resources) < 200:
            break
        start += 200
    if cfg["sync_groups"]:
        members = {}
        for p in people:
            for g in p["groups"]:
                if ids.get(p["email"]):
                    members.setdefault(g, []).append({"value": ids[p["email"]]})
        for name, mem in members.items():
            status, found = scim("GET", "/Groups?filter=displayName%20eq%20" + q(name) + "&excludedAttributes=members",
                                 tenant, base)
            existing = (found.get("Resources") or [None])[0] if status == 200 else None
            group = {"schemas": ["urn:ietf:params:scim:schemas:core:2.0:Group"], "displayName": name,
                     "members": mem}
            if existing:
                status, _ = scim("PUT", "/Groups/" + existing["id"], tenant, base, group)
            else:
                status, _ = scim("POST", "/Groups", tenant, base, group)
            stats["groups"] += 1 if status in (200, 201) else 0
    stats["errors"] = stats["errors"][:20]
    return stats


def run(cfg):
    with LOCK:
        started = int(time.time())
        try:
            stats = sync(cfg)
            result = {"at": started, "ok": True, **stats}
        except Exception as err:  # noqa: BLE001 - le résultat est affiché à l'administrateur
            result = {"at": started, "ok": False, "error": str(err)[:300]}
        with db() as c:
            c.execute("UPDATE settings SET last_run = ?, last_result = ? WHERE tenant = ?",
                      (started, json.dumps(result, ensure_ascii=False), cfg["tenant"]))
        log("sync", tenant=cfg["tenant"], **{k: v for k, v in result.items() if k != "errors"})
        return result


def scheduler():
    while True:
        time.sleep(30)
        try:
            with db() as c:
                due = c.execute("SELECT * FROM settings WHERE last_run + interval_minutes * 60 <= ?",
                                (int(time.time()),)).fetchall()
            for cfg in due:
                run(dict(cfg))
        except Exception as err:  # noqa: BLE001
            log("scheduler_error", error=str(err)[:200])


# --- Interface ------------------------------------------------------------------------

e = html.escape


def page(prefix, s, error="", message=""):
    s = dict(s) if s else {}
    v = lambda k: e(str(s.get(k, DEFAULTS.get(k, ""))))  # noqa: E731
    result = ""
    if s.get("last_result"):
        r = json.loads(s["last_result"])
        when = time.strftime("%d/%m/%Y %H:%M", time.localtime(r["at"]))
        if r.get("ok"):
            result = ('<p>Dernière synchronisation le %s : %d compte(s) créé(s), %d mis à jour, %d désactivé(s), '
                      '%d groupe(s).</p>' % (when, r["created"], r["updated"], r["deactivated"], r["groups"]))
            if r.get("errors"):
                result += '<ul class="small">%s</ul>' % "".join("<li>%s</li>" % e(x) for x in r["errors"])
        else:
            result = '<div class="alert error" role="alert">Échec le %s : %s</div>' % (when, e(r.get("error", "")))
    alert = ('<div class="alert error" role="alert">%s</div>' % e(error) if error else "") + \
            ('<div class="alert success" role="status">%s</div>' % e(message) if message else "")
    actions = ('<div class="row section"><form method="post" action="%s/run" class="panel grow-1"><h2>Synchroniser '
               'maintenant</h2>%s<button class="btn">Lancer la synchronisation</button></form>'
               '<form method="post" action="%s/delete" class="panel grow-1"><h2>Arrêter</h2><p class="small muted">'
               'Les comptes déjà synchronisés restent dans Vigie.</p><button class="btn ghost danger">Supprimer la '
               'configuration</button></form></div>' % (prefix, result, prefix)) if s else ""
    return (
        '<div class="page"><h1>Synchronisation LDAP</h1><p class="lead muted">Vigie lit votre annuaire (Active '
        'Directory, OpenLDAP) et tient à jour comptes et groupes. Les associations groupe → rôle et service se '
        'règlent dans Administration → SSO.</p>%s'
        '<form method="post" action="%s/" class="panel form"><h2>Annuaire</h2>'
        '<label>Adresse <span class="hint">ldaps://dc1.exemple.local:636, ou ldap:// avec StartTLS</span>'
        '<input name="url" value="%s" required></label>'
        '<label>Compte de liaison (DN) <input name="bind_dn" value="%s" required></label>'
        '<label>Mot de passe <span class="hint">%s</span><input name="password" type="password" '
        'autocomplete="new-password"%s></label>'
        '<label>Base de recherche <input name="base_dn" value="%s" required></label>'
        '<label>Filtre des comptes <input name="user_filter" value="%s" required></label>'
        '<fieldset><legend>Attributs</legend><label>Identifiant stable <input name="attr_id" value="%s"></label>'
        '<label>Adresse e-mail <input name="attr_email" value="%s"></label><label>Nom <input name="attr_name" '
        'value="%s"></label><label>Service <input name="attr_department" value="%s"></label><label>Téléphone '
        '<input name="attr_phone" value="%s"></label></fieldset>'
        '<label class="check"><input type="checkbox" name="sync_groups"%s> Synchroniser les groupes (memberOf)</label>'
        '<label>Autorité de certification (PEM, facultatif) <textarea name="ca_pem" rows="3">%s</textarea></label>'
        '<label>Fréquence <select name="interval_minutes">%s</select></label>'
        '<div class="actions"><button class="btn">Enregistrer et tester</button></div></form>%s</div>'
        % (alert, prefix, v("url"), v("bind_dn"),
           "Enregistré (chiffré) : laissez vide pour le conserver." if s else "Compte en lecture seule conseillé.",
           "" if s else " required", v("base_dn"), v("user_filter"), v("attr_id"), v("attr_email"), v("attr_name"),
           v("attr_department"), v("attr_phone"), " checked" if s.get("sync_groups", 1) else "", v("ca_pem"),
           "".join('<option value="%d"%s>%s</option>' % (m, " selected" if s.get("interval_minutes", 60) == m else "", t)
                   for m, t in ((15, "Toutes les 15 minutes"), (60, "Toutes les heures"), (360, "Toutes les 6 heures"),
                                (1440, "Une fois par jour"))),
           actions))


class Handler(BaseHTTPRequestHandler):
    server_version = "VigieLDAP/1"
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
        self.send(code, body, "text/html; charset=utf-8", [("X-Vigie-Layout", "fragment"),
                                                            ("X-Vigie-Title", "Synchronisation LDAP"),
                                                            ("Cache-Control", "no-store")])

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
        if length > 64 * 1024:
            return self.send(413, "Trop volumineux.")
        body = self.rfile.read(length).decode("utf-8", "replace")
        if path == "/vigie/events":
            return self.send(204)
        who = self.admin()
        if not who:
            return None
        tenant = who["tenant"]["slug"]
        current = self.settings(tenant)
        if path in ("/", ""):
            f = {k: v[0] for k, v in urllib.parse.parse_qs(body).items()}
            cfg = {k: f.get(k, DEFAULTS.get(k, "")).strip()[:2000] for k in
                   ("url", "bind_dn", "base_dn", "user_filter", "attr_id", "attr_email", "attr_name",
                    "attr_department", "attr_phone")}
            cfg["ca_pem"] = f.get("ca_pem", "")[:20000]
            cfg["sync_groups"] = 1 if f.get("sync_groups") == "on" else 0
            try:
                cfg["interval_minutes"] = int(f.get("interval_minutes", "60"))
            except ValueError:
                cfg["interval_minutes"] = 60
            if cfg["interval_minutes"] not in (15, 60, 360, 1440):
                cfg["interval_minutes"] = 60
            err = check_host(cfg["url"])
            if not err and not all(cfg[k] for k in ("bind_dn", "base_dn", "user_filter")):
                err = "Compte de liaison, base et filtre sont requis."
            password = f.get("password", "")
            if not err and not password and not current:
                err = "Mot de passe requis."
            cfg["password"] = seal(password) if password else (current["password"] if current else "")
            cfg.update(tenant=tenant, base_url=self.headers.get("X-Vigie-Base-Url", ""))
            if not err:
                try:
                    connect(cfg, unseal(cfg["password"])).unbind()
                except Exception as e2:  # noqa: BLE001
                    err = "Connexion impossible : %s" % str(e2)[:200]
            if err:
                return self.html(page(self.prefix, current or cfg, err), 400)
            cols = list(cfg)
            with db() as c:
                c.execute("INSERT INTO settings (%s) VALUES (%s) ON CONFLICT(tenant) DO UPDATE SET %s"
                          % (",".join(cols), ",".join("?" * len(cols)),
                             ",".join("%s=excluded.%s" % (k, k) for k in cols if k != "tenant")),
                          [cfg[k] for k in cols])
            log("settings_saved", tenant=tenant, by=who["user"]["email"])
            return self.html(page(self.prefix, self.settings(tenant),
                                  message="Connexion réussie : configuration enregistrée."))
        if path == "/run" and current:
            run(dict(current))
            return self.html(page(self.prefix, self.settings(tenant)))
        if path == "/delete":
            with db() as c:
                c.execute("DELETE FROM settings WHERE tenant = ?", (tenant,))
            return self.send(303, "", headers=[("Location", self.prefix + "/")])
        return self.send(404, "Page introuvable.")


def main():
    if len(SECRET) < 32:
        sys.exit("VIGIE_EXTENSION_SECRET : 32 caractères au moins requis")
    migrate()
    threading.Thread(target=scheduler, daemon=True).start()
    log("start", port=PORT, mock=bool(MOCK))
    ThreadingHTTPServer(("0.0.0.0", PORT), Handler).serve_forever()


if __name__ == "__main__":
    main()
