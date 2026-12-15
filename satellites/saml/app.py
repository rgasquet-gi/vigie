#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Vigie — satellite « Connexion SAML 2.0 ».

Fournisseur de service SAML 2.0 pour les espaces dont l'annuaire ne parle pas
OpenID Connect (ADFS, Shibboleth, anciens portails…). Chaque espace déclare son
fournisseur d'identité (identifiant, adresse SSO, certificat de signature).

Parcours :
  1. bouton « Se connecter avec… » de la page de connexion → /public/login :
     requête d'authentification (liaison HTTP-Redirect) vers le fournisseur ;
  2. le fournisseur poste la réponse signée sur /public/acs ;
  3. le satellite vérifie signature, émetteur, audience, destinataire, dates,
     InResponseTo et rejeu, puis rend la main au pont de connexion de Vigie
     (/sso/bridge/<slug>?t=…), qui ouvre la session.

Configuration :
  PORT, VIGIE_EXTENSION_SLUG (saml), VIGIE_EXTENSION_SECRET, DATA_DIR
  SAML_CLOCK_SKEW        tolérance d'horloge en secondes (120)
"""
import base64
import hashlib
import hmac
import html
import json
import os
import secrets
import sqlite3
import sys
import time
import urllib.parse
import zlib
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from lxml import etree
from signxml import InvalidInput, InvalidSignature, XMLVerifier
from cryptography import x509

PORT = int(os.environ.get("PORT", "8000"))
SLUG = os.environ.get("VIGIE_EXTENSION_SLUG", "saml")
SECRET = os.environ.get("VIGIE_EXTENSION_SECRET", "")
DATA_DIR = os.environ.get("DATA_DIR", "/data")
SKEW = int(os.environ.get("SAML_CLOCK_SKEW", "120"))

NS = {
    "samlp": "urn:oasis:names:tc:SAML:2.0:protocol",
    "saml": "urn:oasis:names:tc:SAML:2.0:assertion",
    "ds": "http://www.w3.org/2000/09/xmldsig#",
}
SUCCESS = "urn:oasis:names:tc:SAML:2.0:status:Success"
EMAIL_ATTRS = ["email", "mail", "emailaddress", "urn:oid:0.9.2342.19200300.100.1.3",
               "http://schemas.xmlsoap.org/ws/2005/05/identity/claims/emailaddress"]
NAME_ATTRS = ["displayname", "name", "cn", "urn:oid:2.16.840.1.113730.3.1.241",
              "http://schemas.xmlsoap.org/ws/2005/05/identity/claims/name"]
# Analyseur sans entités externes ni accès réseau (XXE, « billion laughs »).
PARSER = etree.XMLParser(resolve_entities=False, no_network=True, huge_tree=False, remove_comments=True)


def log(event, **fields):
    print(json.dumps({"event": event, **fields}, ensure_ascii=False), flush=True)


def db():
    conn = sqlite3.connect(os.path.join(DATA_DIR, "saml.db"), timeout=10)
    conn.row_factory = sqlite3.Row
    return conn


def migrate():
    os.makedirs(DATA_DIR, exist_ok=True)
    with db() as c:
        c.execute("""CREATE TABLE IF NOT EXISTS settings (
            tenant TEXT PRIMARY KEY, idp_entity TEXT NOT NULL, idp_sso_url TEXT NOT NULL,
            idp_cert TEXT NOT NULL, domains TEXT NOT NULL DEFAULT '', auto_create INTEGER NOT NULL DEFAULT 0,
            idp_initiated INTEGER NOT NULL DEFAULT 0, updated_at INTEGER NOT NULL)""")
        c.execute("""CREATE TABLE IF NOT EXISTS requests (
            id TEXT PRIMARY KEY, tenant TEXT NOT NULL, expires_at INTEGER NOT NULL)""")
        try:
            c.execute("ALTER TABLE requests ADD COLUMN nonce TEXT")
        except sqlite3.OperationalError:
            pass  # colonne déjà présente
        c.execute("""CREATE TABLE IF NOT EXISTS seen (
            id TEXT PRIMARY KEY, expires_at INTEGER NOT NULL)""")


def sign(message):
    return hmac.new(SECRET.encode(), message.encode(), hashlib.sha256).hexdigest()


def b64url(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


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


def bridge_token(tenant, sub, email, name, s, nonce):
    now = int(time.time())
    payload = {
        "ext": SLUG, "tenant": tenant, "sub": sub, "email": email, "name": name,
        "create": bool(s["auto_create"]), "domains": s["domains"],
        "iat": now, "exp": now + 60, "jti": secrets.token_urlsafe(18),
    }
    if nonce:
        # Lie la connexion au navigateur qui l'a lancée (cookie posé par Vigie).
        payload["nonce"] = nonce
    body = b64url(json.dumps(payload).encode())
    return "%s.%s" % (body, sign(body))


def sp_urls(base_url):
    root = base_url.rstrip("/") + "/m/%s/public" % SLUG
    return root + "/metadata", root + "/acs"


def check_cert(pem):
    try:
        cert = x509.load_pem_x509_certificate(pem.encode())
    except ValueError:
        return "Certificat illisible : collez le certificat PEM (-----BEGIN CERTIFICATE-----)."
    if cert.not_valid_after_utc < datetime.now(timezone.utc):
        return "Ce certificat a expiré."
    return None


def parse_time(value):
    return datetime.strptime(value[:19], "%Y-%m-%dT%H:%M:%S").replace(tzinfo=timezone.utc).timestamp()


class SamlError(Exception):
    pass


def validate(xml_b64, s, acs_url, sp_entity, tenant):
    """Réponse SAML vérifiée → (sujet, adresse, nom, nonce). Lève SamlError."""
    try:
        raw = base64.b64decode(xml_b64, validate=False)
        if len(raw) > 200_000:
            raise SamlError("réponse trop volumineuse")
        doc = etree.fromstring(raw, PARSER)
    except (ValueError, etree.XMLSyntaxError) as err:
        raise SamlError("réponse illisible") from err
    if doc.tag != "{%s}Response" % NS["samlp"]:
        raise SamlError("ce n'est pas une réponse SAML")
    status = doc.find("samlp:Status/samlp:StatusCode", NS)
    if status is None or status.get("Value") != SUCCESS:
        raise SamlError("le fournisseur a refusé l'authentification")
    # Une seule assertion, en clair : toute autre forme est refusée
    # (assertions chiffrées non prises en charge, enveloppements).
    if len(doc.findall(".//saml:Assertion", NS)) != 1 or doc.find(".//saml:EncryptedAssertion", NS) is not None:
        raise SamlError("une assertion unique et non chiffrée est attendue")
    dest = doc.get("Destination")
    if dest and dest != acs_url:
        raise SamlError("destination inattendue")
    # Seul le contenu effectivement signé est lu ensuite (parade aux
    # attaques par enveloppement de signature).
    try:
        signed = XMLVerifier().verify(doc, x509_cert=s["idp_cert"]).signed_xml
    except (InvalidSignature, InvalidInput) as err:
        raise SamlError("signature invalide") from err
    if signed.tag == "{%s}Assertion" % NS["saml"]:
        assertion = signed
    else:
        found = signed.findall("saml:Assertion", NS)
        if len(found) != 1:
            raise SamlError("assertion absente ou multiple")
        assertion = found[0]
    issuer = assertion.findtext("saml:Issuer", namespaces=NS)
    if (issuer or "").strip() != s["idp_entity"]:
        raise SamlError("émetteur inattendu")
    now = time.time()
    cond = assertion.find("saml:Conditions", NS)
    if cond is None:
        raise SamlError("conditions absentes")
    if cond.get("NotBefore") and parse_time(cond.get("NotBefore")) > now + SKEW:
        raise SamlError("assertion pas encore valide")
    if not cond.get("NotOnOrAfter") or parse_time(cond.get("NotOnOrAfter")) <= now - SKEW:
        raise SamlError("assertion expirée")
    audiences = [a.text.strip() for a in cond.findall("saml:AudienceRestriction/saml:Audience", NS) if a.text]
    if sp_entity not in audiences:
        raise SamlError("audience inattendue")
    subject = assertion.find("saml:Subject", NS)
    name_id = subject.findtext("saml:NameID", namespaces=NS) if subject is not None else None
    if not name_id:
        raise SamlError("sujet absent")
    confirmed = None
    for sc in subject.findall("saml:SubjectConfirmation", NS):
        if sc.get("Method") != "urn:oasis:names:tc:SAML:2.0:cm:bearer":
            continue
        data = sc.find("saml:SubjectConfirmationData", NS)
        if data is None or data.get("Recipient") != acs_url:
            continue
        if not data.get("NotOnOrAfter") or parse_time(data.get("NotOnOrAfter")) <= now - SKEW:
            continue
        confirmed = data
        break
    if confirmed is None:
        raise SamlError("confirmation du sujet invalide")
    in_response_to = confirmed.get("InResponseTo") or doc.get("InResponseTo")
    with db() as c:
        c.execute("DELETE FROM requests WHERE expires_at < ?", (int(now),))
        c.execute("DELETE FROM seen WHERE expires_at < ?", (int(now),))
        nonce = None
        if in_response_to:
            req = c.execute("SELECT nonce FROM requests WHERE id = ? AND tenant = ?",
                            (in_response_to, tenant)).fetchone()
            gone = c.execute("DELETE FROM requests WHERE id = ? AND tenant = ?", (in_response_to, tenant)).rowcount
            if gone != 1 or req is None:
                raise SamlError("requête inconnue ou déjà utilisée")
            nonce = req["nonce"]
        elif not s["idp_initiated"]:
            raise SamlError("connexion initiée par le fournisseur non autorisée")
        aid = assertion.get("ID") or ""
        try:
            c.execute("INSERT INTO seen (id, expires_at) VALUES (?, ?)", ("%s:%s" % (tenant, aid), int(now) + 86400))
        except sqlite3.IntegrityError as err:
            raise SamlError("assertion déjà utilisée") from err
    attrs = {}
    for a in assertion.findall("saml:AttributeStatement/saml:Attribute", NS):
        v = a.findtext("saml:AttributeValue", namespaces=NS)
        if v:
            attrs[(a.get("Name") or "").lower()] = v.strip()
            if a.get("FriendlyName"):
                attrs[a.get("FriendlyName").lower()] = v.strip()
    email = next((attrs[k.lower()] for k in EMAIL_ATTRS if k.lower() in attrs), None)
    if not email and "@" in name_id:
        email = name_id.strip()
    if not email or "@" not in email or len(email) > 254:
        raise SamlError("adresse e-mail absente")
    name = next((attrs[k.lower()] for k in NAME_ATTRS if k.lower() in attrs), None)
    if not name:
        given, sn = attrs.get("givenname", ""), attrs.get("sn", "") or attrs.get("surname", "")
        name = ("%s %s" % (given, sn)).strip() or None
    return name_id.strip()[:255], email.lower(), (name or "")[:200], nonce


def authn_request(s, acs_url, sp_entity, tenant, nonce=None):
    rid = "_" + secrets.token_hex(20)
    instant = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    xml = ('<samlp:AuthnRequest xmlns:samlp="%s" xmlns:saml="%s" ID="%s" Version="2.0" IssueInstant="%s" '
           'Destination="%s" AssertionConsumerServiceURL="%s" '
           'ProtocolBinding="urn:oasis:names:tc:SAML:2.0:bindings:HTTP-POST">'
           '<saml:Issuer>%s</saml:Issuer>'
           '<samlp:NameIDPolicy AllowCreate="true"/></samlp:AuthnRequest>') % (
        NS["samlp"], NS["saml"], rid, instant, html.escape(s["idp_sso_url"]), html.escape(acs_url),
        html.escape(sp_entity))
    deflated = zlib.compress(xml.encode())[2:-4]
    with db() as c:
        c.execute("INSERT INTO requests (id, tenant, expires_at, nonce) VALUES (?, ?, ?, ?)",
                  (rid, tenant, int(time.time()) + 600, nonce))
    sep = "&" if "?" in s["idp_sso_url"] else "?"
    return s["idp_sso_url"] + sep + urllib.parse.urlencode({"SAMLRequest": base64.b64encode(deflated).decode()})


def metadata(sp_entity, acs_url):
    return ('<?xml version="1.0" encoding="UTF-8"?>\n'
            '<md:EntityDescriptor xmlns:md="urn:oasis:names:tc:SAML:2.0:metadata" entityID="%s">'
            '<md:SPSSODescriptor AuthnRequestsSigned="false" WantAssertionsSigned="true" '
            'protocolSupportEnumeration="urn:oasis:names:tc:SAML:2.0:protocol">'
            '<md:NameIDFormat>urn:oasis:names:tc:SAML:1.1:nameid-format:emailAddress</md:NameIDFormat>'
            '<md:AssertionConsumerService Binding="urn:oasis:names:tc:SAML:2.0:bindings:HTTP-POST" '
            'Location="%s" index="0" isDefault="true"/>'
            '</md:SPSSODescriptor></md:EntityDescriptor>\n') % (html.escape(sp_entity), html.escape(acs_url))


def page(prefix, base_url, s, error="", message=""):
    e = html.escape
    sp_entity, acs = sp_urls(base_url)
    s = s or {}
    checked = lambda k: " checked" if s.get(k) else ""
    alert = ""
    if error:
        alert = '<div class="alert error" role="alert">%s</div>' % e(error)
    elif message:
        alert = '<div class="alert success" role="status">%s</div>' % e(message)
    delete = ""
    if s:
        delete = ('<form method="post" action="%s/delete" class="form">'
                  '<div class="actions"><button class="btn secondary">Désactiver la connexion SAML</button></div>'
                  '</form>') % e(prefix)
    return """
<section class="panel" aria-labelledby="h-saml">
  <h1 id="h-saml">Connexion SAML 2.0</h1>
  <p class="muted">Vos collaborateurs se connectent avec le compte de votre annuaire (ADFS, Shibboleth,
  Okta, Entra ID…). La double authentification est alors gérée par votre fournisseur d'identité.</p>
  %s
  <h2>À déclarer chez votre fournisseur d'identité</h2>
  <dl class="kv">
    <dt>Identifiant (Entity ID)</dt><dd><code>%s</code></dd>
    <dt>Adresse de retour (ACS, liaison POST)</dt><dd><code>%s</code></dd>
    <dt>Métadonnées</dt><dd><a href="%s/public/metadata">Télécharger les métadonnées</a></dd>
    <dt>Attributs attendus</dt><dd>adresse e-mail (<code>mail</code> ou NameID), nom affiché (facultatif)</dd>
  </dl>
  <h2>Votre fournisseur d'identité</h2>
  <form method="post" action="%s/" class="form">
    <label>Identifiant du fournisseur (Entity ID)
      <input name="idp_entity" required maxlength="500" value="%s"></label>
    <label>Adresse de connexion unique (SSO, liaison HTTP-Redirect)
      <input name="idp_sso_url" type="url" required maxlength="1000" value="%s" placeholder="https://"></label>
    <label>Certificat de signature (PEM)
      <textarea name="idp_cert" rows="6" required spellcheck="false">%s</textarea></label>
    <label>Domaines autorisés (séparés par des virgules, vide : tous)
      <input name="domains" maxlength="500" value="%s" placeholder="exemple.fr"></label>
    <label class="check"><input type="checkbox" name="auto_create" value="1"%s>
      Créer le compte à la première connexion</label>
    <label class="check"><input type="checkbox" name="idp_initiated" value="1"%s>
      Accepter les connexions lancées depuis le portail du fournisseur</label>
    <div class="actions"><button class="btn">Enregistrer</button></div>
  </form>
  %s
</section>""" % (alert, e(sp_entity), e(acs), e(prefix), e(prefix), e(s.get("idp_entity", "")),
                 e(s.get("idp_sso_url", "")), e(s.get("idp_cert", "")), e(s.get("domains", "")),
                 checked("auto_create"), checked("idp_initiated"), delete)


def error_page(text):
    return """
<section class="panel" aria-labelledby="h-saml-err">
  <h1 id="h-saml-err">Connexion impossible</h1>
  <div class="alert error" role="alert">%s</div>
  <p><a class="btn" href="/login">Revenir à la page de connexion</a></p>
</section>""" % html.escape(text)


class Handler(BaseHTTPRequestHandler):
    server_version = "vigie-saml"
    sys_version = ""

    def log_message(self, fmt, *args):
        pass

    def send(self, code, body="", ctype="text/plain; charset=utf-8", headers=()):
        data = body.encode() if isinstance(body, str) else body
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        for k, v in headers:
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(data)

    def html(self, body, code=200, title="Connexion SAML"):
        self.send(code, body, "text/html; charset=utf-8",
                  [("X-Vigie-Layout", "fragment"), ("X-Vigie-Title", title)])

    def redirect(self, location):
        self.send(303, "", headers=[("Location", location)])

    @property
    def prefix(self):
        return self.headers.get("X-Forwarded-Prefix", "/m/%s" % SLUG)

    @property
    def base_url(self):
        return self.headers.get("X-Vigie-Base-Url", "")

    @property
    def tenant(self):
        return self.headers.get("X-Vigie-Tenant", "")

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
            r = c.execute("SELECT * FROM settings WHERE tenant = ?", (tenant,)).fetchone()
            return dict(r) if r else None

    def do_GET(self):
        path = urllib.parse.urlsplit(self.path).path
        if path == "/health":
            return self.send(200, "ok")
        sp_entity, acs = sp_urls(self.base_url)
        if path == "/public/metadata":
            return self.send(200, metadata(sp_entity, acs), "application/samlmetadata+xml")
        if path == "/public/login":
            s = self.settings(self.tenant)
            if not s or not self.base_url:
                return self.html(error_page("La connexion SAML n'est pas configurée pour cet espace."), 404)
            nonce = self.headers.get("X-Vigie-Login-Nonce") or None
            return self.redirect(authn_request(s, acs, sp_entity, self.tenant, nonce))
        if path in ("/", ""):
            who = self.admin()
            if who:
                self.html(page(self.prefix, self.base_url, self.settings(who["tenant"]["slug"])))
            return None
        return self.send(404, "Page introuvable.")

    def do_POST(self):
        path = urllib.parse.urlsplit(self.path).path
        length = int(self.headers.get("Content-Length") or 0)
        if length > 512 * 1024:
            return self.send(413, "Trop volumineux.")
        body = self.rfile.read(length).decode("utf-8", "replace")
        if path == "/vigie/events":
            return self.send(204)
        if path == "/public/acs":
            return self.acs(urllib.parse.parse_qs(body))
        who = self.admin()
        if not who:
            return None
        tenant = who["tenant"]["slug"]
        current = self.settings(tenant)
        if path in ("/", ""):
            form = {k: v[0].strip() for k, v in urllib.parse.parse_qs(body).items()}
            s = {
                "idp_entity": form.get("idp_entity", "")[:500],
                "idp_sso_url": form.get("idp_sso_url", "")[:1000],
                "idp_cert": form.get("idp_cert", "").replace("\r\n", "\n"),
                "domains": ",".join(d.strip().lower() for d in form.get("domains", "").split(",") if d.strip())[:500],
                "auto_create": 1 if form.get("auto_create") else 0,
                "idp_initiated": 1 if form.get("idp_initiated") else 0,
            }
            err = None
            if not s["idp_entity"]:
                err = "L'identifiant du fournisseur est requis."
            elif not s["idp_sso_url"].startswith("https://") or any(ch in s["idp_sso_url"] for ch in " #\\"):
                err = "L'adresse de connexion doit commencer par https://."
            else:
                err = check_cert(s["idp_cert"])
            if err:
                return self.html(page(self.prefix, self.base_url, {**(current or {}), **s}, err), 400)
            with db() as c:
                c.execute("INSERT INTO settings (tenant, idp_entity, idp_sso_url, idp_cert, domains, auto_create, "
                          "idp_initiated, updated_at) VALUES (?,?,?,?,?,?,?,?) ON CONFLICT(tenant) DO UPDATE SET "
                          "idp_entity=excluded.idp_entity, idp_sso_url=excluded.idp_sso_url, "
                          "idp_cert=excluded.idp_cert, domains=excluded.domains, auto_create=excluded.auto_create, "
                          "idp_initiated=excluded.idp_initiated, updated_at=excluded.updated_at",
                          (tenant, s["idp_entity"], s["idp_sso_url"], s["idp_cert"], s["domains"],
                           s["auto_create"], s["idp_initiated"], int(time.time())))
            log("settings_saved", tenant=tenant, by=who["user"]["email"])
            return self.html(page(self.prefix, self.base_url, self.settings(tenant),
                                  message="Connexion SAML enregistrée."))
        if path == "/delete":
            with db() as c:
                c.execute("DELETE FROM settings WHERE tenant = ?", (tenant,))
            log("settings_deleted", tenant=tenant, by=who["user"]["email"])
            return self.redirect(self.prefix + "/")
        return self.send(404, "Page introuvable.")

    def acs(self, form):
        tenant = self.tenant
        s = self.settings(tenant)
        if not s or not self.base_url:
            return self.html(error_page("La connexion SAML n'est pas configurée pour cet espace."), 404)
        sp_entity, acs = sp_urls(self.base_url)
        try:
            sub, email, name, nonce = validate((form.get("SAMLResponse") or [""])[0], s, acs, sp_entity, tenant)
        except SamlError as err:
            log("saml_rejected", tenant=tenant, reason=str(err))
            return self.html(error_page("La réponse du fournisseur d'identité a été refusée (%s)." % err), 400)
        log("saml_accepted", tenant=tenant, email=email)
        return self.redirect("/sso/bridge/%s?t=%s" % (SLUG, bridge_token(tenant, sub, email, name, s, nonce)))


def main():
    if len(SECRET) < 32:
        sys.exit("VIGIE_EXTENSION_SECRET : 32 caractères au moins requis")
    migrate()
    log("start", port=PORT)
    ThreadingHTTPServer(("0.0.0.0", PORT), Handler).serve_forever()


if __name__ == "__main__":
    main()
