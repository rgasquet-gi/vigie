#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Passkeys de bout en bout dans Chromium, avec l'authentificateur virtuel de
Chrome (protocole CDP) : enregistrement, connexion, compteur, retrait.

Prérequis : instance où le test de fumée a tourné.
Usage : BASE=… PSQL=… python3 scripts/passkey-test.py
"""
import base64
import hashlib
import hmac
import os
import shlex
import struct
import subprocess
import sys
import time
import urllib.error
import urllib.request

from playwright.sync_api import sync_playwright

BASE = os.environ.get("BASE", "http://localhost:8080")
PSQL = shlex.split(os.environ.get("PSQL", "psql postgres://vigie:vigie@localhost:5432/vigie"))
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


def next_step():
    step = int(time.time()) // 30
    while int(time.time()) // 30 == step:
        time.sleep(1)


SECRET = sql("SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")
chrome = os.environ.get("CHROME", "/usr/bin/google-chrome")

with sync_playwright() as p:
    browser = p.chromium.launch(executable_path=chrome if os.path.exists(chrome) else None)
    ctx = browser.new_context()
    page = ctx.new_page()
    cdp = ctx.new_cdp_session(page)
    cdp.send("WebAuthn.enable")
    auth = cdp.send("WebAuthn.addVirtualAuthenticator", {"options": {
        "protocol": "ctap2", "transport": "internal", "hasResidentKey": True,
        "hasUserVerification": True, "isUserVerified": True, "automaticPresenceSimulation": True}})

    def login(code=True):
        page.goto(BASE + "/login")
        page.fill("input[name=email]", "admin@exemple.fr")
        page.fill("input[name=password]", "une-phrase-de-passe-solide")
        page.press("input[name=password]", "Enter")
        page.wait_for_load_state()
        if code:
            next_step()
            page.fill("input[name=code]", totp(SECRET))
            page.press("input[name=code]", "Enter")
            page.wait_for_load_state()

    print("Enregistrement")
    login()
    page.goto(BASE + "/account/mfa")
    check("formulaire d'ajout affiché", page.is_visible("#passkey-add"))
    page.fill("#passkey-add input[name=name]", "Ordinateur de test")
    page.click("#passkey-add button")
    page.wait_for_selector("text=Ordinateur de test", timeout=10000)
    check("passkey enregistrée et listée", sql("SELECT count(*) FROM passkeys") == "1"
          and sql("SELECT rp_id FROM passkeys") == "localhost")
    check("événement journalisé", sql("SELECT count(*) FROM audit_log WHERE action='auth.passkey_added'") == "1")
    page.fill("#passkey-add input[name=name]", "Doublon")
    page.click("#passkey-add button")
    page.wait_for_selector("#passkey-error:not([hidden])", timeout=10000)
    check("même authentificateur refusé (excludeCredentials)", sql("SELECT count(*) FROM passkeys") == "1")

    print("Connexion")
    ctx.clear_cookies()
    login(code=False)
    check("bouton proposé à la vérification", page.is_visible("#passkey-login"))
    page.click("#passkey-login")
    page.wait_for_url(BASE + "/", timeout=10000)
    check("connecté par passkey", page.url == BASE + "/" and
          sql("SELECT count(*) FROM audit_log WHERE action='auth.mfa_verified' AND detail->>'via'='passkey'") == "1")
    check("compteur et dernier usage mis à jour",
          sql("SELECT (sign_count > 0 AND last_used_at IS NOT NULL)::text FROM passkeys") == "true")
    resp = page.goto(BASE + "/admin/users")
    check("session élevée : pages d'administration accessibles", resp.status == 200 and "/login/mfa" not in page.url)

    print("Refus")
    ctx.clear_cookies()
    login(code=False)
    r = page.request.post(BASE + "/login/mfa/passkey", data={
        "id": "AAAA", "clientDataJSON": "e30", "authenticatorData": "AAAA", "signature": "AAAA"},
        headers={"Origin": BASE})
    check("réponse forgée refusée", r.status in (400, 401))
    cdp.send("WebAuthn.setUserVerified", {"authenticatorId": auth["authenticatorId"], "isUserVerified": False})
    page.click("#passkey-login")
    page.wait_for_selector("#passkey-error:not([hidden])", timeout=10000)
    check("sans vérification de l'utilisateur : refusé", "/login/mfa" in page.url)
    cdp.send("WebAuthn.setUserVerified", {"authenticatorId": auth["authenticatorId"], "isUserVerified": True})

    print("Retrait")
    next_step()
    page.fill("input[name=code]", totp(SECRET))
    page.press("input[name=code]", "Enter")
    page.wait_for_load_state()
    page.goto(BASE + "/account/mfa")
    page.click("text=Retirer")
    page.wait_for_load_state()
    check("passkey retirée", sql("SELECT count(*) FROM passkeys") == "0")
    ctx.clear_cookies()
    login(code=False)
    check("plus de bouton sans passkey", not page.is_visible("#passkey-login"))
    browser.close()

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a, **k):
        return None


req = urllib.request.Request(BASE + "/account/passkeys/options", method="POST", data=b"")
try:
    urllib.request.build_opener(NoRedirect).open(req)
    anon = False
except urllib.error.HTTPError as e:
    anon = e.code in (303, 401, 403)
check("options refusées sans session", anon)
sys.exit(1 if FAILED else 0)
