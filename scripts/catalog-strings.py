#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Extrait les textes du catalogue fourni (contenus sans espace) vers
locales/catalog/sources.json : { empreinte : texte français }.

Les traductions (locales/catalog/<langue>.json) reprennent les mêmes
empreintes ; `cargo test` vérifie qu'aucune ne manque.
Usage : PSQL="psql postgres://…" python3 scripts/catalog-strings.py
"""
import hashlib, json, os, shlex, subprocess

PSQL = shlex.split(os.environ.get("PSQL", "psql postgres://vigie:vigie@localhost:5432/vigie"))
JSON_KEYS = {"why", "text", "label", "statement", "feedback"}


def q(sql):
    out = subprocess.run(PSQL + ["-tA", "-c", "SELECT coalesce(json_agg(x), '[]') FROM (%s) x" % sql],
                         capture_output=True, text=True, check=True).stdout
    return json.loads(out)


def key(s):
    return hashlib.sha256(s.encode()).hexdigest()[:16]


texts = []
for r in q("SELECT title, summary, content_html FROM courses WHERE tenant_id IS NULL"):
    texts += [r["title"], r["summary"], r["content_html"]]
for r in q("SELECT q.prompt, q.options, q.explanation FROM quiz_questions q JOIN courses c ON c.id = q.course_id "
           "WHERE c.tenant_id IS NULL"):
    texts += [r["prompt"], r["explanation"], *r["options"]]


def walk(v):
    if isinstance(v, dict):
        for k, x in v.items():
            if k in JSON_KEYS and isinstance(x, str):
                texts.append(x)
            else:
                walk(x)
    elif isinstance(v, list):
        for x in v:
            walk(x)


for r in q("SELECT e.title, e.intro, e.data FROM exercises e JOIN courses c ON c.id = e.course_id "
           "WHERE c.tenant_id IS NULL"):
    texts += [r["title"], r["intro"]]
    walk(r["data"])
for r in q("SELECT name, subject, sender_name, body_html FROM phishing_templates WHERE tenant_id IS NULL"):
    texts += [r["name"], r["subject"], r["sender_name"], r["body_html"]]
for r in q("SELECT title, summary, body_html FROM toolkit_resources WHERE tenant_id IS NULL"):
    texts += [r["title"], r["summary"], r["body_html"]]

sources = {key(t): t for t in texts if t and t.strip()}
path = os.path.join(os.path.dirname(__file__), "..", "locales", "catalog", "sources.json")
with open(path, "w") as f:
    json.dump(dict(sorted(sources.items())), f, ensure_ascii=False, indent=1)
    f.write("\n")
print(len(sources), "textes,", sum(len(t.split()) for t in sources.values()), "mots")
