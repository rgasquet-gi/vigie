#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Satellite « Connexion SAML 2.0 » et pont de connexion du cœur.

Le fournisseur d'identité est simulé : le test signe lui-même les réponses
SAML (signxml) avec une clé et un certificat générés à la volée.

Prérequis : instance où le test de fumée a tourné, lancée avec
  EXTENSIONS='[{"slug":"saml","name":"Connexion SAML","url":"http://127.0.0.1:9700","menu":"SAML",
               "roles":["admin"],"login_label":"Se connecter avec l annuaire"}]'
  EXTENSION_SECRET_SAML=…
et le satellite : PORT=9700 VIGIE_EXTENSION_SECRET=… DATA_DIR=… python3 satellites/saml/app.py
Usage : BASE=… PSQL=… python3 scripts/saml-test.py
"""
import base64
import copy
import datetime
import hashlib
import hmac
import http.cookiejar
import os
import re
import shlex
import struct
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import zlib

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import rsa
from cryptography.x509.oid import NameOID
from lxml import etree
from signxml import XMLSigner

BASE = os.environ.get("BASE", "http://localhost:8080")
PSQL = shlex.split(os.environ.get("PSQL", "psql postgres://vigie:vigie@localhost:5432/vigie"))
IDP = "https://idp.exemple.fr/adfs/services/trust"
SSO = "https://idp.exemple.fr/adfs/ls/"
FAILED = False


def check(label, ok):
    global FAILED
    print(("  \033[32m✓\033[0m " if ok else "  \033[31m✗\033[0m ") + label)
    FAILED |= not ok


def sql(q):
    return subprocess.run(PSQL + ["-tA", "-c", q], capture_output=True, text=True, check=True).stdout.strip()


def keypair(cn):
    key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, cn)])
    now = datetime.datetime.now(datetime.timezone.utc)
    cert = (x509.CertificateBuilder().subject_name(name).issuer_name(name).public_key(key.public_key())
            .serial_number(x509.random_serial_number()).not_valid_before(now - datetime.timedelta(days=1))
            .not_valid_after(now + datetime.timedelta(days=365)).sign(key, hashes.SHA256()))
    return (key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
                              serialization.NoEncryption()),
            cert.public_bytes(serialization.Encoding.PEM).decode())


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


class Client:
    def __init__(self):
        self.jar = http.cookiejar.CookieJar()
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.jar), NoRedirect)

    def req(self, path, data=None, headers=None):
        body = urllib.parse.urlencode(data).encode() if isinstance(data, dict) else data
        r = urllib.request.Request(path if path.startswith("http") else BASE + path, data=body,
                                   headers=headers or {})
        try:
            resp = self.opener.open(r)
        except urllib.error.HTTPError as e:
            resp = e
        return resp.status, resp.headers, resp.read().decode("utf-8", "replace")


def totp(secret):
    key = base64.b32decode(secret + "=" * (-len(secret) % 8))
    h = hmac.new(key, struct.pack(">Q", int(time.time()) // 30), hashlib.sha1).digest()
    o = h[-1] & 15
    return "%06d" % ((struct.unpack(">I", h[o:o + 4])[0] & 0x7fffffff) % 1000000)


def iso(delta):
    t = datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(seconds=delta)
    return t.strftime("%Y-%m-%dT%H:%M:%SZ")


def response(key, cert, *, in_response_to=None, email="nina.durand@exemple.fr", audience=None,
             recipient=None, not_after=300, issuer=IDP, sign_whole=False, aid=None, nameid=None):
    audience = audience or SP_ENTITY
    recipient = recipient or ACS
    irt = ' InResponseTo="%s"' % in_response_to if in_response_to else ""
    aid = aid or "_a" + os.urandom(12).hex()
    xml = f"""<samlp:Response xmlns:samlp="urn:oasis:names:tc:SAML:2.0:protocol" xmlns:saml="urn:oasis:names:tc:SAML:2.0:assertion" ID="_r{os.urandom(8).hex()}" Version="2.0" IssueInstant="{iso(0)}" Destination="{ACS}"{irt}>
<saml:Issuer>{issuer}</saml:Issuer>
<samlp:Status><samlp:StatusCode Value="urn:oasis:names:tc:SAML:2.0:status:Success"/></samlp:Status>
<saml:Assertion ID="{aid}" Version="2.0" IssueInstant="{iso(0)}">
<saml:Issuer>{issuer}</saml:Issuer>
<saml:Subject><saml:NameID Format="urn:oasis:names:tc:SAML:2.0:nameid-format:persistent">{nameid or "id-" + email.split("@")[0]}</saml:NameID>
<saml:SubjectConfirmation Method="urn:oasis:names:tc:SAML:2.0:cm:bearer"><saml:SubjectConfirmationData NotOnOrAfter="{iso(not_after)}" Recipient="{recipient}"{irt}/></saml:SubjectConfirmation></saml:Subject>
<saml:Conditions NotBefore="{iso(-30)}" NotOnOrAfter="{iso(not_after)}"><saml:AudienceRestriction><saml:Audience>{audience}</saml:Audience></saml:AudienceRestriction></saml:Conditions>
<saml:AuthnStatement AuthnInstant="{iso(0)}"><saml:AuthnContext><saml:AuthnContextClassRef>urn:oasis:names:tc:SAML:2.0:ac:classes:PasswordProtectedTransport</saml:AuthnContextClassRef></saml:AuthnContext></saml:AuthnStatement>
<saml:AttributeStatement>
<saml:Attribute Name="http://schemas.xmlsoap.org/ws/2005/05/identity/claims/emailaddress"><saml:AttributeValue>{email}</saml:AttributeValue></saml:Attribute>
<saml:Attribute Name="displayName"><saml:AttributeValue>Nina Durand</saml:AttributeValue></saml:Attribute>
</saml:AttributeStatement>
</saml:Assertion></samlp:Response>"""
    doc = etree.fromstring(xml.encode())
    signer = XMLSigner(c14n_algorithm="http://www.w3.org/2001/10/xml-exc-c14n#")
    if sign_whole:
        signed = signer.sign(doc, key=key, cert=cert)
    else:
        assertion = doc.find("{urn:oasis:names:tc:SAML:2.0:assertion}Assertion")
        signed_assertion = signer.sign(assertion, key=key, cert=cert)
        doc.replace(assertion, signed_assertion)
        signed = doc
    return etree.tostring(signed)


def post_acs(c, xml):
    return c.req("/m/saml/public/acs", {"SAMLResponse": base64.b64encode(xml).decode()},
                 {"Origin": "https://idp.exemple.fr", "Sec-Fetch-Site": "cross-site"})


def start(c):
    st, h, _ = c.req("/m/saml/public/login")
    loc = h.get("Location", "")
    q = urllib.parse.parse_qs(urllib.parse.urlsplit(loc).query)
    raw = zlib.decompress(base64.b64decode(q["SAMLRequest"][0]), -15)
    rid = etree.fromstring(raw).get("ID")
    return st, loc, raw, rid


# ---------------------------------------------------------------------------
KEY, CERT = keypair("idp.exemple.fr")
OTHER_KEY, OTHER_CERT = keypair("intrus.example")
admin = Client()
admin.req("/login", {"email": "admin@exemple.fr", "password": "une-phrase-de-passe-solide"})
step = int(time.time()) // 30
while int(time.time()) // 30 <= step:
    time.sleep(1)
admin.req("/login/mfa", {"code": totp(sql("SELECT totp_secret FROM users WHERE email='admin@exemple.fr'"))})

print("Configuration")
st, _, page = admin.req("/m/saml/")
check("page d'administration", st == 200 and "Connexion SAML 2.0" in page)
SP_ENTITY = re.search(r"Identifiant \(Entity ID\)</dt><dd><code>([^<]+)</code>", page).group(1)
ACS = re.search(r"liaison POST\)</dt><dd><code>([^<]+)</code>", page).group(1)
check("adresses du fournisseur de service publiées", SP_ENTITY.endswith("/m/saml/public/metadata")
      and ACS.endswith("/m/saml/public/acs"))
form = {"idp_entity": IDP, "idp_sso_url": SSO, "idp_cert": CERT, "domains": "exemple.fr", "auto_create": "1"}
st, _, page = admin.req("/m/saml/", {**form, "idp_cert": "pas un certificat"})
check("certificat illisible refusé", st == 400 and "Certificat illisible" in page)
st, _, page = admin.req("/m/saml/", {**form, "idp_sso_url": "http://idp.exemple.fr/"})
check("adresse SSO non https refusée", st == 400 and "https://" in page)
st, _, page = admin.req("/m/saml/", form)
check("configuration enregistrée", st == 200 and "Connexion SAML enregistrée" in page)
anon = Client()
st, h, meta = anon.req("/m/saml/public/metadata")
check("métadonnées publiques", st == 200 and "AssertionConsumerService" in meta and ACS in meta)
st, _, page = anon.req("/login")
check("bouton sur la page de connexion", 'href="/m/saml/public/login"' in page
      and "Se connecter avec l" in page)

print("Connexion initiée par Vigie")
user = Client()
st, loc, raw, rid = start(user)
check("redirection vers le fournisseur d'identité", st == 303 and loc.startswith(SSO + "?SAMLRequest="))
check("requête d'authentification correcte", rid and b"AssertionConsumerServiceURL=\"%s\"" % ACS.encode() in raw)
good = response(KEY, CERT, in_response_to=rid)
st, h, _ = post_acs(user, good)
bridge = h.get("Location", "")
check("réponse acceptée malgré l'origine du fournisseur (POST intersite)",
      st == 303 and bridge.startswith("/sso/bridge/saml?t="))
st, h, _ = user.req(bridge)
check("pont : session ouverte", st == 303 and h.get("Location") == "/" and "vigie_session" in str(h))
st, h, page = user.req("/")
if st in (302, 303):
    st, _, page = user.req(h["Location"])
check("espace de l'utilisateur ouvert", st == 200 and "Nina Durand" in page)
check("compte créé et associé", sql("SELECT role || '|' || external_id FROM users WHERE email='nina.durand@exemple.fr'")
      == "learner|saml|id-nina.durand")
check("connexion journalisée", sql("SELECT count(*) FROM audit_log WHERE action='auth.sso_login' "
                                   "AND detail->>'issuer'='saml'") == "1")
st, h, _ = user.req(bridge)
check("jeton du pont à usage unique", st == 303 and "sso=echec" in h.get("Location", ""))
attacker, victim = Client(), Client()
_, _, _, rid = start(attacker)
_, h, _ = post_acs(attacker, response(KEY, CERT, in_response_to=rid, email="nina.durand@exemple.fr"))
forced = h.get("Location", "")
rejected_before = int(sql("SELECT count(*) FROM audit_log WHERE action='auth.sso_rejected' AND detail->>'reason'='navigateur'"))
st, h, _ = victim.req(forced)
check("connexion forcée refusée : jeton lié au navigateur qui a lancé la connexion",
      st == 303 and "sso=echec" in h.get("Location", "") and
      int(sql("SELECT count(*) FROM audit_log WHERE action='auth.sso_rejected' AND detail->>'reason'='navigateur'")) == rejected_before + 1)
st, h, _ = attacker.req(forced)
check("le même jeton reste valable dans le bon navigateur", st == 303 and h.get("Location") == "/")
st, _, page = post_acs(Client(), good)
check("rejeu de la réponse refusé", st == 400 and "refusée" in page)

print("Réponses frauduleuses")


def refused(label, xml, needle):
    st, h, page = post_acs(Client(), xml)
    check(label, st == 400 and needle in page and not h.get("Location"))


_, _, _, rid = start(Client())
tampered = response(KEY, CERT, in_response_to=rid).replace(b"nina.durand@exemple.fr", b"admin@exemple.fr")
assert tampered.count(b"admin@exemple.fr") == 1
refused("assertion modifiée après signature", tampered, "signature invalide")
_, _, _, rid = start(Client())
refused("signée par une autre clé", response(OTHER_KEY, OTHER_CERT, in_response_to=rid), "signature invalide")
_, _, _, rid = start(Client())
refused("audience d'un autre service", response(KEY, CERT, in_response_to=rid, audience="https://autre.example/"),
        "audience")
_, _, _, rid = start(Client())
refused("destinataire inattendu", response(KEY, CERT, in_response_to=rid, recipient="https://autre.example/acs"),
        "confirmation du sujet")
_, _, _, rid = start(Client())
refused("assertion expirée", response(KEY, CERT, in_response_to=rid, not_after=-600), "expirée")
_, _, _, rid = start(Client())
refused("autre émetteur", response(KEY, CERT, in_response_to=rid, issuer="https://intrus.example/"), "émetteur")
refused("requête inconnue", response(KEY, CERT, in_response_to="_inconnue"), "requête inconnue")
refused("connexion initiée par le fournisseur non autorisée", response(KEY, CERT),
        "non autorisée")
# Enveloppement : assertion signée valide déplacée, fausse assertion visible.
_, _, _, rid = start(Client())
doc = etree.fromstring(response(KEY, CERT, in_response_to=rid))
ns = "{urn:oasis:names:tc:SAML:2.0:assertion}"
real = doc.find(ns + "Assertion")
fake = copy.deepcopy(real)
fake.remove(fake.find("{http://www.w3.org/2000/09/xmldsig#}Signature"))
fake.find(ns + "AttributeStatement/" + ns + "Attribute/" + ns + "AttributeValue").text = "admin@exemple.fr"
fake.set("ID", "_fake")
doc.insert(list(doc).index(real), fake)
refused("enveloppement de signature (XSW)", etree.tostring(doc), "assertion")
check("aucune session pour l'administrateur par SAML",
      sql("SELECT count(*) FROM users WHERE email='admin@exemple.fr' AND external_id LIKE 'saml|%'") == "0")
xxe = (b'<?xml version="1.0"?><!DOCTYPE r [<!ENTITY x SYSTEM "file:///etc/passwd">]>'
       b'<samlp:Response xmlns:samlp="urn:oasis:names:tc:SAML:2.0:protocol">&x;</samlp:Response>')
st, _, page = post_acs(Client(), xxe)
check("entité externe (XXE) non résolue", st == 400 and "root:" not in page)

print("Options et domaines")
admin.req("/m/saml/", {**form, "idp_initiated": "1"})
st, h, _ = post_acs(Client(), response(KEY, CERT, aid="_idp1"))
check("connexion initiée par le fournisseur, une fois autorisée", st == 303
      and h.get("Location", "").startswith("/sso/bridge/saml?t="))
idp_bridge = h.get("Location", "")
st, h, _ = Client().req(idp_bridge)
st2, h2, _ = Client().req(idp_bridge)
check("jeton sans nonce (portail du fournisseur) : accepté une fois, rejeu refusé",
      h.get("Location") == "/" and "sso=echec" in h2.get("Location", ""))
c = Client()
_, _, _, rid = start(c)
st, h, _ = post_acs(c, response(KEY, CERT, in_response_to=rid, email="eve@ailleurs.example"))
st, h, _ = c.req(h.get("Location", ""))
check("domaine non autorisé : refus explicite", "sso=domaine" in h.get("Location", ""))
admin.req("/m/saml/", {**form, "auto_create": ""})
c = Client()
_, _, _, rid = start(c)
_, h, _ = post_acs(c, response(KEY, CERT, in_response_to=rid, email="inconnu@exemple.fr"))
_, h, _ = c.req(h.get("Location", ""))
check("sans création automatique : compte inconnu refusé", "sso=inconnu" in h.get("Location", ""))
st, _, page = Client().req("/login?sso=inconnu")
check("message d'erreur sur la page de connexion", "Aucun compte ne correspond" in page)

print("Accès")
st, _, _ = user.req("/m/saml/")
check("administration réservée aux administrateurs", st == 403)
st, h, _ = admin.req("/m/saml/delete", {})
st, _, page = Client().req("/m/saml/public/login")
check("désactivée : plus de redirection", st == 404 and "pas configurée" in page)
sql("UPDATE users SET is_active = true WHERE email='nina.durand@exemple.fr'")

sys.exit(1 if FAILED else 0)
