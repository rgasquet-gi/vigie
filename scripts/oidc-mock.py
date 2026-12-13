#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Fournisseur OpenID Connect factice pour les tests (pip install cryptography).

Usage : python3 scripts/oidc-mock.py [port]   → émetteur http://127.0.0.1:<port>

Il approuve toute demande sans écran de connexion. L'identité renvoyée et les
anomalies à simuler se règlent avant chaque connexion :
  POST /_next  sub=…&email=…&name=…&email_verified=true|false|absent
               &tamper=none|nonce|signature|audience|expired
Client attendu : client_id « vigie », secret « secret-de-test ».
"""
import base64
import hashlib
import json
import secrets
import sys
import time
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import padding, rsa

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 9000
ISSUER = f"http://127.0.0.1:{PORT}"
CLIENT_ID, CLIENT_SECRET = "vigie", "secret-de-test"
KEY = rsa.generate_private_key(public_exponent=65537, key_size=2048)
OTHER_KEY = rsa.generate_private_key(public_exponent=65537, key_size=2048)
NEXT = {"sub": "u-1", "email": "sso@exemple.fr", "name": "Sam Sso", "email_verified": "true", "tamper": "none"}
CODES = {}


def b64(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def jwk():
    n = KEY.public_key().public_numbers()
    to_bytes = lambda i: i.to_bytes((i.bit_length() + 7) // 8, "big")
    return {"kty": "RSA", "use": "sig", "alg": "RS256", "kid": "k1", "n": b64(to_bytes(n.n)), "e": b64(to_bytes(n.e))}


def sign(claims: dict, key) -> str:
    header = b64(json.dumps({"alg": "RS256", "typ": "JWT", "kid": "k1"}).encode())
    payload = b64(json.dumps(claims).encode())
    signature = key.sign(f"{header}.{payload}".encode(), padding.PKCS1v15(), hashes.SHA256())
    return f"{header}.{payload}.{b64(signature)}"


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, status, body=b"", headers=None):
        self.send_response(status)
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def json(self, obj, status=200):
        self.reply(status, json.dumps(obj).encode(), {"Content-Type": "application/json"})

    def form(self):
        length = int(self.headers.get("Content-Length", 0))
        return dict(urllib.parse.parse_qsl(self.rfile.read(length).decode()))

    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        q = dict(urllib.parse.parse_qsl(url.query))
        if url.path == "/.well-known/openid-configuration":
            return self.json({
                "issuer": ISSUER,
                "authorization_endpoint": f"{ISSUER}/authorize",
                "token_endpoint": f"{ISSUER}/token",
                "jwks_uri": f"{ISSUER}/jwks",
                "response_types_supported": ["code"],
                "subject_types_supported": ["public"],
                "id_token_signing_alg_values_supported": ["RS256"],
                "token_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post"],
                "code_challenge_methods_supported": ["S256"],
            })
        if url.path == "/jwks":
            return self.json({"keys": [jwk()]})
        if url.path == "/authorize":
            if q.get("client_id") != CLIENT_ID or q.get("code_challenge_method") != "S256" or "openid" not in q.get("scope", ""):
                return self.reply(400, b"demande invalide")
            code = secrets.token_urlsafe(24)
            CODES[code] = {**NEXT, "nonce": q.get("nonce"), "challenge": q.get("code_challenge"), "redirect_uri": q["redirect_uri"]}
            target = q["redirect_uri"] + "?" + urllib.parse.urlencode({"code": code, "state": q.get("state", "")})
            return self.reply(302, headers={"Location": target})
        self.reply(404)

    def do_POST(self):
        url = urllib.parse.urlparse(self.path)
        data = self.form()
        if url.path == "/_next":
            NEXT.update({"tamper": "none", "email_verified": "true"})
            NEXT.update(data)
            return self.json(NEXT)
        if url.path == "/token":
            auth = self.headers.get("Authorization", "")
            if auth.startswith("Basic "):
                cid, _, secret = base64.b64decode(auth[6:]).decode().partition(":")
                cid, secret = urllib.parse.unquote(cid), urllib.parse.unquote(secret)
            else:
                cid, secret = data.get("client_id"), data.get("client_secret")
            if (cid, secret) != (CLIENT_ID, CLIENT_SECRET):
                return self.json({"error": "invalid_client"}, 401)
            grant = CODES.pop(data.get("code", ""), None)
            if not grant or data.get("redirect_uri") != grant["redirect_uri"]:
                return self.json({"error": "invalid_grant"}, 400)
            verifier = data.get("code_verifier", "")
            if b64(hashlib.sha256(verifier.encode()).digest()) != grant["challenge"]:
                return self.json({"error": "invalid_grant", "error_description": "PKCE"}, 400)
            now = int(time.time())
            claims = {"iss": ISSUER, "sub": grant["sub"], "aud": CLIENT_ID, "iat": now, "exp": now + 300,
                      "nonce": grant["nonce"], "name": grant["name"]}
            if grant.get("email"):
                claims["email"] = grant["email"]
            if grant["email_verified"] in ("true", "false"):
                claims["email_verified"] = grant["email_verified"] == "true"
            key = KEY
            tamper = grant["tamper"]
            if tamper == "nonce":
                claims["nonce"] = "autre-nonce"
            elif tamper == "audience":
                claims["aud"] = "autre-client"
            elif tamper == "expired":
                claims["exp"] = now - 3600
                claims["iat"] = now - 7200
            elif tamper == "signature":
                key = OTHER_KEY
            return self.json({"access_token": secrets.token_urlsafe(16), "token_type": "Bearer",
                              "expires_in": 300, "id_token": sign(claims, key)})
        self.reply(404)


if __name__ == "__main__":
    print(f"fournisseur OIDC de test : {ISSUER}", flush=True)
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
