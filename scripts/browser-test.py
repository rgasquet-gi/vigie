#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Parcours de Vigie dans un vrai navigateur (Chromium, via Playwright).

Vérifie ce que les tests en ligne de commande ne voient pas : comportement réel
des en-têtes de sécurité (CSP, Referrer-Policy, protection intersite) sur les
formulaires, exécution des scripts, absence d'erreur JavaScript.

À lancer après scripts/smoke-test.sh, sur la même base (compte admin@exemple.fr).
Usage : BASE=http://localhost:8080 PSQL="psql <url>" python3 scripts/browser-test.py
Option : CHROME_PATH=/chemin/vers/chrome pour utiliser un Chrome installé.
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
EMAIL, PASSWORD = "admin@exemple.fr", "une-phrase-de-passe-solide"
COURSE = "00000000-0000-4000-8000-000000000101"

failures = []


def check(label, ok):
    print(f"  {'✓' if ok else '✗'} {label}")
    if not ok:
        failures.append(label)


def sql(query):
    return subprocess.check_output(PSQL + ["-tA", "-c", query], text=True).strip()


def totp(secret):
    key = base64.b32decode(secret + "=" * (-len(secret) % 8))
    digest = hmac.new(key, struct.pack(">Q", int(time.time()) // 30), hashlib.sha1).digest()
    offset = digest[-1] & 15
    return "%06d" % ((struct.unpack(">I", digest[offset:offset + 4])[0] & 0x7FFFFFFF) % 1000000)


def main():
    problems = []
    with sync_playwright() as p:
        options = {"args": ["--no-sandbox"]}
        if os.environ.get("CHROME_PATH"):
            options["executable_path"] = os.environ["CHROME_PATH"]
        browser = p.chromium.launch(**options)
        page = browser.new_context(viewport={"width": 1280, "height": 900}).new_page()
        page.on("console", lambda m: m.type == "error" and problems.append(m.text))
        page.on("pageerror", lambda e: problems.append(str(e)))
        # Les violations CSP sont remontées comme erreurs.
        page.add_init_script(
            "document.addEventListener('securitypolicyviolation', e => "
            "console.error('CSP : ' + e.violatedDirective + ' ' + e.blockedURI));"
        )

        print("Connexion et double authentification")
        page.goto(f"{BASE}/login")
        page.fill("input[name=email]", EMAIL)
        page.fill("input[name=password]", PASSWORD)
        page.click("form button.btn")
        page.wait_for_load_state()
        check("le formulaire de connexion est accepté par le serveur", page.url.endswith("/login/mfa"))
        time.sleep(31 - time.time() % 30)  # pas TOTP neuf : les codes sont à usage unique
        page.fill("input[name=code]", totp(sql(f"SELECT totp_secret FROM users WHERE email='{EMAIL}'")))
        page.click("form button.btn")
        page.wait_for_load_state()
        check("accès à l'accueil après la MFA", page.url.rstrip("/") == BASE and "Bonjour" in page.inner_text("main"))

        print("Formation, quiz et exercice")
        has_exercises = sql("SELECT to_regclass('public.exercises') IS NOT NULL") == "t"
        page.goto(f"{BASE}/training/{COURSE}")
        if has_exercises:
            check("animation présente dans le module", page.locator("figure.anim-hook svg").count() == 1)
        rows = sql(f"SELECT id || ':' || correct_index FROM quiz_questions WHERE course_id='{COURSE}' ORDER BY position").split()
        for row in rows:
            qid, idx = row.split(":")
            page.locator(f"input[name='q_{qid}'][value='{idx}']").check()
        page.click("form.quiz button.btn")
        page.wait_for_load_state()
        check("quiz envoyé et corrigé", "module validé avec 100" in page.inner_text("main"))
        if has_exercises:
            spot = sql(f"SELECT id FROM exercises WHERE course_id='{COURSE}' AND kind='spot'")
            page.goto(f"{BASE}/training/{COURSE}/exercises/{spot}")
            for part in "bcdef":
                page.click(f"label.part:has(input[name=part_{part}])")
            check("les indices cochés sont surlignés (CSS :has)", page.locator("label.part:has(input:checked)").count() == 5)
            page.click("form.spot button.btn")
            page.wait_for_load_state()
            check("exercice noté côté serveur", "Parfait : 100 %" in page.inner_text("main"))

        print("Scripts sous CSP stricte")
        page.goto(f"{BASE}/toolkit/tools/url")
        page.fill("#url", "http://192.168.1.10/login-verify")
        check("analyseur de lien : script exécuté", "signal" in page.inner_text("#url-verdict"))
        page.goto(f"{BASE}/admin/branding")
        page.click("button.swatch.green")
        preview = page.eval_on_selector("#brand-preview", "e => e.style.getPropertyValue('--preview')")
        check("aperçu de la marque mis à jour en direct", preview == "#0b7a53")

        print("Déconnexion")
        page.click("form[action='/logout'] button")
        page.wait_for_load_state()
        check("déconnexion (formulaire POST)", page.url.endswith("/login"))
        browser.close()

    check("aucune erreur JavaScript ni violation CSP", not problems)
    for problem in problems:
        print("    ", problem)
    if failures:
        print("\nDes tests navigateur ont échoué.")
        sys.exit(1)
    print("\nTous les tests navigateur sont passés.")


if __name__ == "__main__":
    main()
