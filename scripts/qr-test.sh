#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Affiches QR de sensibilisation : création, affiche PDF, scans anonymes.
# Prérequis : instance où le test de fumée a tourné.
# Usage : BASE=… PSQL=… scripts/qr-test.sh
set -u

BASE="${BASE:-http://localhost:8080}"
PSQL="${PSQL:-psql postgres://vigie:vigie@localhost:5432/vigie}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
FAILED=0
pass() { printf '  \033[32m✓\033[0m %s\n' "$1"; }
fail() { printf '  \033[31m✗\033[0m %s\n' "$1"; FAILED=1; }
check() { if eval "$2"; then pass "$1"; else fail "$1"; fi; }
sql() { $PSQL -tA -c "$1"; }
LAST_STEP=0
next_step() {
  while [ "$(( $(date +%s) / 30 ))" -le "$LAST_STEP" ]; do sleep 1; done
  LAST_STEP=$(( $(date +%s) / 30 ))
}
totp() {
  python3 - "$1" <<'PY'
import base64, hmac, hashlib, struct, sys, time
key = base64.b32decode(sys.argv[1] + "=" * (-len(sys.argv[1]) % 8))
h = hmac.new(key, struct.pack(">Q", int(time.time()) // 30), hashlib.sha1).digest()
o = h[-1] & 15
print("%06d" % ((struct.unpack(">I", h[o:o + 4])[0] & 0x7fffffff) % 1000000))
PY
}
A="$TMP/admin"; a() { curl -s -b "$A" -c "$A" "$@"; }
a -o /dev/null "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide
LAST_STEP=$(( $(date +%s) / 30 )); next_step
a -o /dev/null "$BASE/login/mfa" -d "code=$(totp "$(sql "SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")")"

echo "Affiches"
check "accroche inconnue refusée" 'a "$BASE/phishing/qr" -d name=X -d lure=inconnue | grep -q "accroche requis"'
check "affiche créée" 'a "$BASE/phishing/qr" -d "name=Hall d'"'"'accueil" -d lure=wifi -d location=Accueil | grep -q "Affiche « Hall"'
ID=$(sql "SELECT id FROM qr_posters ORDER BY created_at DESC LIMIT 1")
TOKEN=$(sql "SELECT token FROM qr_posters WHERE id='$ID'")
code=$(a -o "$TMP/a.pdf" -w '%{http_code}' "$BASE/phishing/qr/$ID/poster.pdf")
check "affiche PDF téléchargée" '[ "$code" = 200 ] && head -c 5 "$TMP/a.pdf" | grep -q "%PDF-"'
if command -v pdftoppm >/dev/null && python3 -c "import cv2" 2>/dev/null; then
  pdftoppm -r 100 -png -singlefile "$TMP/a.pdf" "$TMP/a"
  DECODED=$(python3 -c "import cv2,sys; print(cv2.QRCodeDetector().detectAndDecode(cv2.imread(sys.argv[1]))[0])" "$TMP/a.png")
  check "QR code lisible et pointant vers /q/<jeton>" '[[ "$DECODED" == */q/$TOKEN ]]'
fi

echo "Scans"
check "scan : page pédagogique" 'curl -s "$BASE/q/$TOKEN" | grep -q "Ce QR code était un exercice"'
curl -s -o /dev/null "$BASE/q/$TOKEN"
check "scans comptés" '[ "$(sql "SELECT count(*) FROM qr_scans WHERE poster_id='"'"'$ID'"'"'")" = 2 ]'
check "aucune donnée personnelle conservée" '[ "$(sql "SELECT count(*) FROM information_schema.columns WHERE table_name='"'"'qr_scans'"'"'")" = 3 ]'
check "page pédagogique sans formulaire" '! curl -s "$BASE/q/$TOKEN" | grep -q "<form"'
check "jeton inconnu : 404" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/q/$(printf "d%.0s" $(seq 64))")" = 404 ] && [ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/q/abc")" = 404 ]'
check "résultat affiché" 'a "$BASE/phishing/qr" | grep -q "<td class=\"num\">3</td>"'
a -o /dev/null -X POST "$BASE/phishing/qr/$ID/close"
curl -s -o /dev/null "$BASE/q/$TOKEN"
check "affiche clôturée : scans plus comptés" '[ "$(sql "SELECT count(*) FROM qr_scans WHERE poster_id='"'"'$ID'"'"'")" = 3 ]'

echo "Droits"
OTHER=$(sql "INSERT INTO tenants (slug, name) VALUES ('autre-qr', 'Autre') RETURNING id" | head -1)
OID=$(sql "INSERT INTO qr_posters (tenant_id, name, lure, token) VALUES ('$OTHER', 'X', 'wifi', encode(gen_random_bytes(32), 'hex')) RETURNING id" 2>/dev/null | head -1)
[ -z "$OID" ] && OID=$(sql "INSERT INTO qr_posters (tenant_id, name, lure, token) VALUES ('$OTHER', 'X', 'wifi', md5(random()::text) || md5(random()::text)) RETURNING id" | head -1)
check "affiche d'un autre espace : 404" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/phishing/qr/$OID/poster.pdf")" = 404 ] && [ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" -X POST "$BASE/phishing/qr/$OID/close")" = 404 ]'
sql "DELETE FROM tenants WHERE id='$OTHER'" >/dev/null
HASH=$(sql "SELECT password_hash FROM users WHERE email='admin@exemple.fr'")
sql "UPDATE users SET password_hash='$HASH', role='learner', is_active=TRUE WHERE email='bob@exemple.fr'" >/dev/null
L="$TMP/l"; curl -s -o /dev/null -b "$L" -c "$L" "$BASE/login" -d email=bob@exemple.fr -d password=une-phrase-de-passe-solide
check "collaborateur : affiches interdites (403)" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$L" "$BASE/phishing/qr")" = 403 ]'

[ "$FAILED" = 0 ] && echo && echo "Tous les tests des affiches QR sont passés." || { echo; echo "Échec de tests des affiches QR."; exit 1; }
