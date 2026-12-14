#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Satellite factice pour scripts/satellites-test.sh.

Usage : python3 scripts/satellite-mock.py <port> <secret> <url de Vigie>

- GET  /                → fragment HTML (X-Vigie-Layout: fragment) affichant
                          l'identité vérifiée ;
- GET  /public/ping     → « pong » et présence éventuelle d'une identité ;
- GET  /headers         → en-têtes reçus, en JSON ;
- GET  /sortie          → redirection hors du satellite ;
- GET  /cookie          → tente de poser un cookie ;
- GET  /api             → appelle /api/v1/users de Vigie avec sa signature ;
- POST /vigie/events    → vérifie la signature et garde l'événement ;
- GET  /_events         → événements reçus (lecture directe par le test).
"""
import base64
import hashlib
import hmac
import json
import secrets
import sys
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT, SECRET, VIGIE = int(sys.argv[1]), sys.argv[2], sys.argv[3].rstrip("/")
EVENTS = []


def sign(msg):
    return hmac.new(SECRET.encode(), msg.encode(), hashlib.sha256).hexdigest()


def identity(header):
    """Vérifie X-Vigie-Identity : charge utile base64url + HMAC, 60 s de validité."""
    if not header or "." not in header:
        return None
    body, mac = header.rsplit(".", 1)
    if not hmac.compare_digest(sign(body), mac):
        return None
    data = json.loads(base64.urlsafe_b64decode(body + "=" * (-len(body) % 4)))
    if data["exp"] < time.time():
        return None
    return data


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send(self, code, body, ctype="text/plain; charset=utf-8", headers=()):
        data = body.encode() if isinstance(body, str) else body
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        for k, v in headers:
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        who = identity(self.headers.get("X-Vigie-Identity"))
        path = self.path
        if path == "/_events":
            return self.send(200, json.dumps(EVENTS), "application/json")
        if path.startswith("/public/ping"):
            return self.send(200, "pong identite=%s" % ("oui" if self.headers.get("X-Vigie-Identity") else "non"))
        if path == "/headers":
            return self.send(200, json.dumps({k.lower(): v for k, v in self.headers.items()}), "application/json")
        if path == "/sortie":
            return self.send(302, "", headers=[("Location", "https://ailleurs.example/vol")])
        if path == "/interne":
            return self.send(303, "", headers=[("Location", "http://127.0.0.1:%d/liste" % PORT)])
        if path == "/cookie":
            return self.send(200, "cookie", headers=[("Set-Cookie", "vigie_session=vol; Path=/")])
        if path == "/api":
            tenant = who["tenant"]["slug"] if who else "inconnu"
            ts = int(time.time())
            nonce = secrets.token_urlsafe(18)
            req = urllib.request.Request(
                VIGIE + "/api/v1/users",
                headers={"Authorization": "Extension sms:%d:%s:%s" % (ts, nonce, sign("sms:%s:%d:%s" % (tenant, ts, nonce))),
                         "Host": self.headers.get("X-Forwarded-Host", "localhost")},
            )
            try:
                with urllib.request.urlopen(req, timeout=5) as r:
                    return self.send(200, r.read(), "application/json")
            except urllib.error.HTTPError as e:
                return self.send(200, json.dumps({"status": e.code}), "application/json")
        if path == "/" or path.startswith("/?"):
            if not who:
                return self.send(401, "identité absente ou invalide")
            html = '<h1>Simulations SMS</h1><p id="qui">%s · %s · %s</p>' % (
                who["user"]["email"], who["user"]["role"], who["tenant"]["slug"])
            return self.send(200, html, "text/html; charset=utf-8",
                             [("X-Vigie-Layout", "fragment"), ("X-Vigie-Title", "Simulations SMS")])
        return self.send(404, "inconnu")

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0))).decode()
        if self.path == "/vigie/events":
            sig = dict(p.split("=", 1) for p in self.headers.get("X-Vigie-Signature", "").split(","))
            if not hmac.compare_digest(sign("%s.%s" % (sig.get("t", ""), body)), sig.get("v1", "")):
                return self.send(401, "signature invalide")
            EVENTS.append(json.loads(body))
            return self.send(204, "")
        who = identity(self.headers.get("X-Vigie-Identity"))
        return self.send(200, "post %s %s" % (who["user"]["email"] if who else "anonyme", body))


ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
