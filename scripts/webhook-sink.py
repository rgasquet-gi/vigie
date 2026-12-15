#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Récepteurs de test : webhooks (HTTP) et syslog (UDP).

Usage : python3 scripts/webhook-sink.py <dossier> [port_http] [port_udp]
- POST /ok, /hec : 200 ; POST /fail : 500. Chaque requête est écrite en JSON
  (chemin, en-têtes, corps) dans <dossier>/http-<n>.json.
- Chaque datagramme syslog est ajouté à <dossier>/syslog.log.
"""
import json
import pathlib
import socket
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

folder = pathlib.Path(sys.argv[1])
folder.mkdir(parents=True, exist_ok=True)
HTTP_PORT = int(sys.argv[2]) if len(sys.argv) > 2 else 9100
UDP_PORT = int(sys.argv[3]) if len(sys.argv) > 3 else 5514
lock = threading.Lock()
count = [0]


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        # Trace d'une redirection suivie (ne doit pas arriver).
        (folder / "followed-get.txt").write_text(self.path)
        self.send_response(200)
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"ok")

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0))).decode()
        with lock:
            count[0] += 1
            n = count[0]
        (folder / f"http-{n:04d}.json").write_text(json.dumps({
            "path": self.path, "headers": {k.lower(): v for k, v in self.headers.items()}, "body": body,
        }))
        status = 500 if self.path.startswith("/fail") else 200
        if self.path.startswith("/redirect"):
            # Redirection vers une « adresse interne » : ne doit jamais être suivie.
            self.send_response(302)
            self.send_header("Location", "/interne")
            self.send_header("Content-Length", "2")
            self.end_headers()
            self.wfile.write(b"ok")
            return
        self.send_response(status)
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"ok")


def syslog():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.bind(("127.0.0.1", UDP_PORT))
    while True:
        data, _ = s.recvfrom(65535)
        with open(folder / "syslog.log", "ab") as f:
            f.write(data + b"\n")


threading.Thread(target=syslog, daemon=True).start()
print(f"récepteurs : http://127.0.0.1:{HTTP_PORT} et udp://127.0.0.1:{UDP_PORT}", flush=True)
ThreadingHTTPServer(("127.0.0.1", HTTP_PORT), Handler).serve_forever()
