#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Relais SMTP de test : enregistre chaque message reçu dans un dossier.

Usage : python3 scripts/smtp-sink.py <dossier> [port]   (pip install aiosmtpd)
Écoute sur 127.0.0.1 uniquement, sans TLS : à réserver aux tests locaux et à la CI.
"""
import pathlib
import sys
import time

from aiosmtpd.controller import Controller


class Save:
    def __init__(self, folder):
        self.folder = pathlib.Path(folder)
        self.folder.mkdir(parents=True, exist_ok=True)
        self.n = 0

    async def handle_DATA(self, server, session, envelope):
        self.n += 1
        name = self.folder / f"{self.n:04d}.eml"
        name.write_bytes(envelope.original_content or envelope.content)
        return "250 Message accepted for delivery"


if __name__ == "__main__":
    controller = Controller(Save(sys.argv[1]), hostname="127.0.0.1", port=int(sys.argv[2]) if len(sys.argv) > 2 else 1025)
    controller.start()
    print(f"relais SMTP de test sur 127.0.0.1:{controller.port}", flush=True)
    try:
        while True:
            time.sleep(3600)
    except KeyboardInterrupt:
        controller.stop()
