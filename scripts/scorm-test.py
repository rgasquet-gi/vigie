#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Satellite « Modules SCORM » dans un vrai navigateur (Chromium).

Prérequis : instance où le test de fumée a tourné, lancée avec
  EXTENSIONS='[{"slug":"scorm","name":"Modules SCORM","url":"http://127.0.0.1:9400","menu":"Modules SCORM",
               "frame_origins":["http://127.0.0.1:9401"],"max_body_mb":50}]'
  EXTENSION_SECRET_SCORM=…
et le satellite : PORT=9400 CONTENT_PORT=9401 CONTENT_URL=http://127.0.0.1:9401 python3 satellites/scorm/app.py
Usage : BASE=… PSQL=… CONTENT=http://127.0.0.1:9401 python3 scripts/scorm-test.py
"""
import base64
import hashlib
import hmac
import http.cookiejar
import io
import os
import shlex
import struct
import subprocess
import sys
import time
import urllib.error
import urllib.request
import urllib.parse
import uuid
import zipfile

from playwright.sync_api import sync_playwright

BASE = os.environ.get("BASE", "http://localhost:8080")
PSQL = shlex.split(os.environ.get("PSQL", "psql postgres://vigie:vigie@localhost:5432/vigie"))
CONTENT = os.environ.get("CONTENT", "http://127.0.0.1:9401")
FAILED = False


def check(label, ok):
    global FAILED
    print(("  \033[32m✓\033[0m " if ok else "  \033[31m✗\033[0m ") + label)
    FAILED |= not ok


def sql(q):
    return subprocess.run(PSQL + ["-tA", "-c", q], capture_output=True, text=True).stdout.strip()


def totp(secret):
    key = base64.b32decode(secret + "=" * (-len(secret) % 8))
    h = hmac.new(key, struct.pack(">Q", int(time.time()) // 30), hashlib.sha1).digest()
    o = h[-1] & 15
    return "%06d" % ((struct.unpack(">I", h[o:o + 4])[0] & 0x7FFFFFFF) % 1000000)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a, **k):
        return None


jar = http.cookiejar.CookieJar()
opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar), NoRedirect)


def call(path, data=None, headers=None):
    req = urllib.request.Request(BASE + path, data=data, headers=headers or {})
    try:
        with opener.open(req) as r:
            return r.status, r.read().decode("utf-8", "replace"), dict(r.headers)
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode("utf-8", "replace"), dict(e.headers)


def form(fields):
    return "&".join("%s=%s" % (k, urllib.parse.quote(v)) for k, v in fields.items()).encode()


def multipart(name, filename, data):
    boundary = uuid.uuid4().hex
    body = (("--%s\r\nContent-Disposition: form-data; name=\"%s\"; filename=\"%s\"\r\n"
             "Content-Type: application/zip\r\n\r\n" % (boundary, name, filename)).encode() + data
            + ("\r\n--%s--\r\n" % boundary).encode())
    return body, {"Content-Type": "multipart/form-data; boundary=%s" % boundary}


def package(files):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        for n, c in files.items():
            z.writestr(n, c)
    return buf.getvalue()


MANIFEST = """<?xml version="1.0"?>
<manifest identifier="m" version="1" xmlns="http://www.imsproject.org/xsd/imscp_rootv1p1p2"
          xmlns:adlcp="http://www.adlnet.org/xsd/adlcp_rootv1p2">
  <metadata><schema>ADL SCORM</schema><schemaversion>1.2</schemaversion></metadata>
  <organizations default="o"><organization identifier="o"><title>Mots de passe (SCORM)</title>
    <item identifier="i" identifierref="r"><title>Leçon</title></item></organization></organizations>
  <resources><resource identifier="r" type="webcontent" adlcp:scormtype="sco" href="sco/index.html">
    <file href="sco/index.html"/></resource></resources>
</manifest>"""
SCO = """<!doctype html><html><body><p id="out">…</p><script>
var api = window.parent.API;
api.LMSInitialize("");
var name = api.LMSGetValue("cmi.core.student_name");
api.LMSSetValue("cmi.core.lesson_status", "passed");
api.LMSSetValue("cmi.core.score.raw", "85");
api.LMSCommit("");
document.getElementById("out").textContent = "ok " + name;
</script></body></html>"""

print("Import")
call("/login", form({"email": "admin@exemple.fr", "password": "une-phrase-de-passe-solide"}))
step = int(time.time()) // 30
while int(time.time()) // 30 == step:
    time.sleep(1)
call("/login/mfa", form({"code": totp(sql("SELECT totp_secret FROM users WHERE email='admin@exemple.fr'"))}))
status, page, _ = call("/m/scorm/")
check("page des modules SCORM dans l'espace", status == 200 and "Importer un paquet SCORM" in page)
body, h = multipart("package", "evil.zip", package({"imsmanifest.xml": MANIFEST, "../evil.txt": "x"}))
status, page, _ = call("/m/scorm/upload", body, h)
check("archive avec remontée de dossier refusée", status == 400 and "Chemin interdit" in page)
body, h = multipart("package", "x.zip", package({"index.html": "x"}))
status, page, _ = call("/m/scorm/upload", body, h)
check("archive sans imsmanifest.xml refusée", status == 400 and "imsmanifest.xml absent" in page)
body, h = multipart("package", "mdp.zip", package({"imsmanifest.xml": MANIFEST, "sco/index.html": SCO}))
status, _, headers = call("/m/scorm/upload", body, h)
check("paquet SCORM 1.2 importé", status == 303 and "Mots de passe (SCORM)" in call("/m/scorm/")[1])

print("Lecture dans le navigateur")
admin_hash = sql("SELECT password_hash FROM users WHERE email='admin@exemple.fr'")
sql("UPDATE users SET password_hash='%s', role='learner', is_active=TRUE WHERE email='alice@exemple.fr'" % admin_hash)
with sync_playwright() as p:
    browser = p.chromium.launch(executable_path=os.environ.get("CHROME", "/usr/bin/google-chrome")
                                if os.path.exists(os.environ.get("CHROME", "/usr/bin/google-chrome")) else None)
    pg = browser.new_page()
    errors = []
    pg.on("console", lambda m: m.type == "error" and errors.append(m.text))
    pg.goto(BASE + "/login")
    pg.fill("input[name=email]", "alice@exemple.fr")
    pg.fill("input[name=password]", "une-phrase-de-passe-solide")
    pg.press("input[name=password]", "Enter")
    pg.wait_for_load_state()
    pg.goto(BASE + "/m/scorm/")
    pg.click('a.btn[href*="/play/"]')
    pg.wait_for_load_state()
    frame = None
    for _ in range(40):
        frame = next((f for f in pg.frames if f.url.startswith(CONTENT) and "/pkg/" in f.url), None)
        if frame and "ok" in (frame.text_content("#out") or ""):
            break
        time.sleep(0.25)
    check("contenu servi par l'origine isolée, API SCORM disponible",
          frame is not None and (frame.text_content("#out") or "").startswith("ok Alice"))
    try:
        pg.wait_for_selector("text=Module terminé : bravo !", timeout=8000)
        done = True
    except Exception:
        done = False
    check("résultat relayé par postMessage et enregistré", done)
    check("aucune erreur de politique de sécurité", not [e for e in errors if "Content Security Policy" in e])
    pg.goto(BASE + "/progression")
    check("module terminé visible dans la progression", "Mots de passe (SCORM)" in pg.content() and "85 %" in pg.content())
    browser.close()

alice = sql("SELECT id FROM users WHERE email='alice@exemple.fr'")
check("formation externe enregistrée par l'API",
      sql("SELECT title || '|' || score FROM external_completions WHERE user_id='%s'" % alice) == "Mots de passe (SCORM)|85")

print("Isolation")
status, _, headers = call("/m/scorm/play/1")
check("page de lecture : cadre limité à l'origine du contenu",
      "frame-src %s" % CONTENT in {k.lower(): v for k, v in headers.items()}.get("content-security-policy", ""))
try:
    urllib.request.urlopen(CONTENT + "/run/" + "a" * 32 + "/pkg/sco/index.html")
    blocked = False
except urllib.error.HTTPError as e:
    blocked = e.code == 403
check("contenu inaccessible sans session", blocked)
token = None
for line in call("/m/scorm/play/1")[1].split('"'):
    if len(line) == 32 and line.replace("-", "a").replace("_", "a").isalnum():
        token = line
try:
    urllib.request.urlopen(CONTENT + "/run/%s/pkg/..%%2f..%%2fscorm.db" % token)
    traversal = False
except urllib.error.HTTPError as e:
    traversal = e.code == 404
check("remontée de dossier refusée sur l'origine du contenu", token is not None and traversal)
status, _, _ = call("/m/scorm/upload", b"x" * (51 * 1024 * 1024), {"Content-Type": "application/zip"})
check("envoi au-delà de max_body_mb refusé par Vigie", status == 413)

sys.exit(1 if FAILED else 0)
