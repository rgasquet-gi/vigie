#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Récepteur OTLP/HTTP de test : enregistre chaque lot de traces reçu.

Usage : python3 scripts/otlp-sink.py <dossier> [port]   (127.0.0.1 uniquement)
"""
import pathlib
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

folder = pathlib.Path(sys.argv[1])
folder.mkdir(parents=True, exist_ok=True)
count = [0]


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        count[0] += 1
        (folder / ("%s-%04d.bin" % (self.path.strip("/").replace("/", "_"), count[0]))).write_bytes(body)
        (folder / ("%04d.type" % count[0])).write_text(self.headers.get("Content-Type", ""))
        self.send_response(200)
        self.send_header("Content-Type", "application/x-protobuf")
        self.send_header("Content-Length", "0")
        self.end_headers()


ThreadingHTTPServer(("127.0.0.1", int(sys.argv[2]) if len(sys.argv) > 2 else 4318), Handler).serve_forever()
