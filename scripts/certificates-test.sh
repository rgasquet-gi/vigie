#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Certificats de fin de parcours (PDF, vérification publique) et saisons.
# Prérequis : instance où le test de fumée a tourné.
# Usage : BASE=… PSQL=… scripts/certificates-test.sh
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
HASH=$(sql "SELECT password_hash FROM users WHERE email='admin@exemple.fr'")
sql "UPDATE users SET password_hash='$HASH', role='learner', is_active=TRUE, name='Bob Durand' WHERE email='bob@exemple.fr'" >/dev/null
L="$TMP/l"; l() { curl -s -b "$L" -c "$L" "$@"; }
l -o /dev/null "$BASE/login" -d email=bob@exemple.fr -d password=une-phrase-de-passe-solide
TID=$(sql "SELECT tenant_id FROM users WHERE email='bob@exemple.fr'")

echo "Certificat"
check "pas de certificat avant la fin du parcours" 'l "$BASE/progression" | grep -q "Validez les" && [ "$(curl -s -o /dev/null -w "%{http_code}" -b "$L" "$BASE/progression/certificate.pdf")" = 400 ]'
for C in $(sql "SELECT id FROM courses c WHERE published AND course_visible(tenant_id, id, '$TID')"); do
  args=(); for q in $(sql "SELECT id || ':' || correct_index FROM quiz_questions WHERE course_id='$C'"); do args+=(-d "q_${q%%:*}=${q##*:}"); done
  l -o /dev/null "$BASE/training/$C/quiz" "${args[@]}"
done
check "parcours terminé : certificat proposé" 'l "$BASE/progression" | grep -q "Télécharger mon certificat"'
code=$(l -o "$TMP/c.pdf" -w '%{http_code}' "$BASE/progression/certificate.pdf")
check "certificat PDF délivré" '[ "$code" = 200 ] && head -c 5 "$TMP/c.pdf" | grep -q "%PDF-"'
l -o /dev/null "$BASE/progression/certificate.pdf"
CODE=$(sql "SELECT code FROM certificates c JOIN users u ON u.id=c.user_id WHERE u.email='bob@exemple.fr'")
check "un seul certificat tant que le parcours ne change pas" '[ "$(sql "SELECT count(*) FROM certificates c JOIN users u ON u.id=c.user_id WHERE u.email='"'"'bob@exemple.fr'"'"'")" = 1 ]'
check "code de vérification au format XXXX-XXXX-XXXX-XXXX" '[[ "$CODE" =~ ^[2-9A-HJKMNP-Z]{4}(-[2-9A-HJKMNP-Z]{4}){3}$ ]]'
check "vérification publique : certificat authentique" 'curl -s "$BASE/certificat/$CODE" | grep -q "Certificat authentique" && curl -s "$BASE/certificat/$CODE" | grep -q "Bob Durand"'
check "code en minuscules accepté" 'curl -s "$BASE/certificat/$(tr A-Z a-z <<<"$CODE")" | grep -q "Certificat authentique"'
check "code inconnu : introuvable (404)" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/certificat/2222-3333-4444-5555")" = 404 ]'
check "code malformé : 404" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/certificat/abc")" = 404 ]'
check "vérification sans donnée superflue" '! curl -s "$BASE/certificat/$CODE" | grep -q "bob@exemple.fr"'
check "délivrance journalisée" '[ "$(sql "SELECT count(*) FROM audit_log WHERE action='"'"'certificate.issued'"'"'")" -ge 1 ]'

echo "Saisons"
TODAY=$(sql "SELECT to_char(now(), 'YYYY-MM-DD')"); IN30=$(sql "SELECT to_char(now() + interval '30 days', 'YYYY-MM-DD')")
a -o /dev/null "$BASE/admin/seasons" -d "name=Hiver" -d "starts_on=$TODAY" -d "ends_on=$IN30"
check "saison créée et affichée en cours" 'a "$BASE/admin/assignments" | grep -q "Hiver" && l "$BASE/progression" | grep -q "Saison « Hiver »"'
check "chevauchement refusé" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/admin/seasons" -d name=Autre -d "starts_on=$TODAY" -d "ends_on=$IN30")" = 400 ]'
check "dates inversées refusées" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/admin/seasons" -d name=X -d starts_on=2030-02-01 -d ends_on=2030-01-01)" = 400 ]'
check "collaborateur : création interdite (403)" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$L" "$BASE/admin/seasons" -d name=X -d starts_on=2031-01-01 -d ends_on=2031-02-01)" = 403 ]'
SID=$(sql "SELECT id FROM seasons WHERE name='Hiver'")
a -o /dev/null -X POST "$BASE/admin/seasons/$SID/delete"
check "saison supprimée" '! l "$BASE/progression" | grep -q "Saison « Hiver »"'

[ "$FAILED" = 0 ] && echo && echo "Tous les tests des certificats et saisons sont passés." || { echo; echo "Échec de tests des certificats et saisons."; exit 1; }
