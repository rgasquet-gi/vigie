#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Vérifie que les liens et ressources internes d'un site statique existent.

Usage : python3 scripts/check-links.py <dossier du site> [préfixe d'URL, /vigie par défaut]
Les liens externes (http, https, mailto) ne sont pas vérifiés.
"""
import sys
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlsplit


class Collector(HTMLParser):
    def __init__(self):
        super().__init__()
        self.refs, self.ids = [], set()

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if "id" in a:
            self.ids.add(a["id"])
        for key in ("href", "src"):
            if a.get(key) and not (tag == "link" and a.get("rel") in ("preconnect", "dns-prefetch")):
                self.refs.append(a[key])


def parse(path, cache):
    if path not in cache:
        c = Collector()
        c.feed(path.read_text(encoding="utf-8", errors="replace"))
        cache[path] = c
    return cache[path]


def main(root, base="/vigie"):
    root = Path(root).resolve()
    cache, errors = {}, []
    for page in sorted(root.rglob("*.html")):
        for ref in parse(page, cache).refs:
            parts = urlsplit(ref)
            if parts.scheme or ref.startswith(("//", "javascript:", "data:")):
                continue
            path = unquote(parts.path)
            if path.startswith("/"):
                # Lien absolu : l'URL publique commence par le préfixe GitHub Pages.
                if not path.startswith(base + "/"):
                    errors.append(f"{page.relative_to(root)} : lien absolu hors du site {ref}")
                    continue
                target = (root / path[len(base) + 1:]).resolve()
            else:
                target = page if not path else (page.parent / path).resolve()
            if target.is_dir():
                target = target / "index.html"
            if not target.exists():
                errors.append(f"{page.relative_to(root)} : lien cassé vers {ref}")
            elif parts.fragment and target.suffix == ".html":
                if unquote(parts.fragment) not in parse(target, cache).ids:
                    errors.append(f"{page.relative_to(root)} : ancre absente {ref}")
    for e in errors:
        print(e)
    print(f"{len(cache)} pages analysées, {len(errors)} problème(s).")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main(*(sys.argv[1:3] or ["_site"])))
