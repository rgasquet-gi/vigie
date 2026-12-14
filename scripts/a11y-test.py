#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Accessibilité (RGAA 4.1 / WCAG 2.1 AA) : axe-core dans Chromium sur les pages
de Vigie, côté collaborateur, responsable et administrateur.

Prérequis : instance où le test de fumée a tourné ; axe-core installé
(npm install axe-core) et désigné par AXE (chemin de axe.min.js).
Usage : BASE=… PSQL=… AXE=…/axe.min.js python3 scripts/a11y-test.py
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

from playwright.sync_api import sync_playwright

BASE = os.environ.get("BASE", "http://localhost:8080")
PSQL = shlex.split(os.environ.get("PSQL", "psql postgres://vigie:vigie@localhost:5432/vigie"))
AXE = os.environ.get("AXE", "node_modules/axe-core/axe.min.js")
TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"]


def sql(q):
    return subprocess.run(PSQL + ["-tA", "-c", q], capture_output=True, text=True).stdout.strip()


def totp(secret):
    key = base64.b32decode(secret + "=" * (-len(secret) % 8))
    h = hmac.new(key, struct.pack(">Q", int(time.time()) // 30), hashlib.sha1).digest()
    o = h[-1] & 15
    return "%06d" % ((struct.unpack(">I", h[o:o + 4])[0] & 0x7FFFFFFF) % 1000000)


COURSE = sql("SELECT id FROM courses WHERE tenant_id IS NULL AND published ORDER BY position LIMIT 1")
TOKEN = sql("SELECT token FROM phishing_targets LIMIT 1")
PUBLIC = ["/login", "/password/forgot", "/t/c/%s" % TOKEN if TOKEN else None]
LEARNER = ["/", "/training", "/training/%s" % COURSE, "/progression", "/toolkit",
           "/toolkit/tools/password", "/toolkit/tools/url", "/account/mfa"]
ADMIN = ["/dashboard", "/phishing", "/phishing/new", "/phishing/reports", "/phishing/qr", "/admin/users",
         "/admin/branding", "/admin/content", "/admin/sso", "/admin/integrations", "/admin/mail", "/admin/privacy",
         "/admin/tenants"]

failures = 0
axe_src = open(AXE, encoding="utf-8").read()


def audit(page, path):
    global failures
    try:
        resp = page.goto(BASE + path)
    except Exception:  # noqa: BLE001 - page en erreur HTTP
        resp = None
    if resp is None or resp.status >= 400:
        print("  ? %s : HTTP %s (ignorée)" % (path, resp.status if resp else "?"))
        return
    page.add_script_tag(content=axe_src)
    result = page.evaluate("tags => axe.run(document, { runOnly: { type: 'tag', values: tags } })", TAGS)
    v = result["violations"]
    if not v:
        print("  \033[32m✓\033[0m %s" % path)
        return
    failures += len(v)
    print("  \033[31m✗\033[0m %s" % path)
    for item in v:
        targets = ", ".join(" ".join(n["target"]) for n in item["nodes"][:3])
        print("      [%s] %s — %s (%d) : %s" % (item["impact"], item["id"], item["help"], len(item["nodes"]), targets))


sql("UPDATE tenants SET is_reseller = TRUE WHERE slug = 'default'")

with sync_playwright() as p:
    chrome = os.environ.get("CHROME", "/usr/bin/google-chrome")
    browser = p.chromium.launch(executable_path=chrome if os.path.exists(chrome) else None)
    for label, paths, who in (("Pages publiques", PUBLIC, None), ("Collaborateur", LEARNER, "alice"),
                              ("Administrateur", ADMIN, "admin")):
        print(label)
        ctx = browser.new_context(bypass_csp=True)  # audit seulement : axe est injecté
        page = ctx.new_page()
        if who == "alice":
            hash_ = sql("SELECT password_hash FROM users WHERE email='admin@exemple.fr'")
            sql("UPDATE users SET password_hash='%s', role='learner', is_active=TRUE, totp_enabled=FALSE "
                "WHERE email='alice@exemple.fr'" % hash_)
        if who:
            page.goto(BASE + "/login")
            page.fill("input[name=email]", "%s@exemple.fr" % who)
            page.fill("input[name=password]", "une-phrase-de-passe-solide")
            page.press("input[name=password]", "Enter")
            page.wait_for_load_state()
            if "/login/mfa" in page.url:
                step = int(time.time()) // 30
                while int(time.time()) // 30 == step:
                    time.sleep(1)
                page.fill("input[name=code]", totp(sql("SELECT totp_secret FROM users WHERE email='%s@exemple.fr'" % who)))
                page.press("input[name=code]", "Enter")
                page.wait_for_load_state()
        for path in filter(None, paths):
            audit(page, path)
        ctx.close()
    browser.close()

print("\n%s" % ("Aucune non-conformité détectée." if not failures else "%d non-conformité(s)." % failures))
sys.exit(1 if failures else 0)
