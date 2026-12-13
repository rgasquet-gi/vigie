#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Satellite « Simulations SMS » branché sur une vraie instance de Vigie.
#
# Prérequis : instance où le test de fumée a tourné, lancée avec
#   EXTENSIONS='[{"slug":"sms","name":"Simulations SMS","url":"http://127.0.0.1:9300","menu":"SMS","roles":["admin","manager"],"events":[]}]'
#   EXTENSION_SECRET_SMS=…
# et le satellite :
#   VIGIE_URL=$BASE VIGIE_EXTENSION_SECRET=… PORT=9300 DATA_DIR=… SMS_OUTBOX=… SMS_RATE=50 python3 satellites/sms/app.py
# Usage : BASE=… PSQL=… OUTBOX=… scripts/sms-test.sh
set -u

BASE="${BASE:-http://localhost:8080}"
PSQL="${PSQL:-psql postgres://vigie:vigie@localhost:5432/vigie}"
OUTBOX="${OUTBOX:?OUTBOX doit désigner le fichier des SMS journalisés}"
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
code() { curl -s -o /dev/null -w '%{http_code}' "$@"; }

sql "UPDATE users SET phone = '+33600000001', is_active = TRUE WHERE email = 'alice@exemple.fr'" >/dev/null
sql "UPDATE users SET phone = '+33600000002', is_active = TRUE WHERE email = 'bob@exemple.fr'" >/dev/null
sql "UPDATE users SET phone = '+33600000003' WHERE email = 'chloe@exemple.fr'" >/dev/null
: > "$OUTBOX"

echo "Campagnes"
check "liste dans la mise en page de l'espace" 'a "$BASE/m/sms/" | grep -q "<h1>Simulations par SMS</h1>"'
form=$(a "$BASE/m/sms/nouvelle")
check "formulaire : services, modules et numéros connus" 'grep -q "<option>Finance</option>" <<<"$form" && grep -q "personne(s) ont un numéro" <<<"$form" && grep -q "option value=\"" <<<"$form"'
check "message sans {lien} refusé" 'a "$BASE/m/sms/nouvelle" -d name=X -d "message=Bonjour" | grep -q "placez {lien}"'
COURSE=$(sql "SELECT id FROM courses WHERE tenant_id IS NULL ORDER BY position OFFSET 3 LIMIT 1")
LOC=$(curl -s -o /dev/null -w '%{redirect_url}' -b "$A" "$BASE/m/sms/nouvelle" -d "name=Colis Finance" \
  --data-urlencode "message={prenom}, votre colis est bloqué : {lien}" -d department=Finance -d "course_id=$COURSE")
check "campagne créée, renvoi vers son détail" '[[ "$LOC" =~ ^$BASE/m/sms/c/[0-9]+$ ]]'
for i in $(seq 1 20); do [ "$(wc -l < "$OUTBOX")" -ge 2 ] && break; sleep 0.5; done
check "deux SMS envoyés (service Finance uniquement)" '[ "$(wc -l < "$OUTBOX")" = 2 ] && ! grep -q "+33600000003" "$OUTBOX"'
LINK=$(python3 -c "import json,sys; print([json.loads(l) for l in open(sys.argv[1]) if '+33600000001' in l][0]['text'].split(' : ')[1])" "$OUTBOX")
check "message personnalisé avec le lien de l'espace" 'grep -q "\"Alice, votre colis est bloqué : $BASE/m/sms/public/c/" "$OUTBOX"'

echo "Clic"
landing=$(curl -s "$LINK")
check "page d'explication publique, aux couleurs de l'espace" 'grep -q "C&#x27;était un exercice\|C'"'"'était un exercice" <<<"$landing" && grep -q "class=\"topbar\"" <<<"$landing"'
check "module assigné aussitôt (formation juste à temps)" 'grep -q "module de formation vous a été assigné" <<<"$landing" && [ "$(sql "SELECT count(*) FROM course_assignments ca JOIN users u ON u.id = ca.user_id WHERE u.email = '"'"'alice@exemple.fr'"'"' AND ca.course_id = '"'"'$COURSE'"'"'")" = 1 ]'
curl -s -o /dev/null "$LINK"
check "second clic : pas de nouvelle affectation" '[ "$(sql "SELECT count(*) FROM course_assignments ca JOIN users u ON u.id = ca.user_id WHERE u.email = '"'"'alice@exemple.fr'"'"' AND ca.course_id = '"'"'$COURSE'"'"'")" = 1 ]'
detail=$(a "$LOC")
check "détail : 2 envoyés, 1 clic (50 %)" 'grep -q "<strong>2</strong> SMS envoyé(s)" <<<"$detail" && grep -q "<strong>1</strong> clic(s) (50 %)" <<<"$detail"'
check "lien inconnu : 404" '[ "$(code "$BASE/m/sms/public/c/inconnu-inconnu-inconnu")" = 404 ]'

echo "Droits"
HASH=$(sql "SELECT password_hash FROM users WHERE email='admin@exemple.fr'")
sql "UPDATE users SET password_hash='$HASH', role='manager', is_active=TRUE, totp_enabled=FALSE, totp_secret=NULL WHERE email='chloe@exemple.fr'" >/dev/null
M="$TMP/m"; curl -s -o /dev/null -b "$M" -c "$M" "$BASE/login" -d email=chloe@exemple.fr -d password=une-phrase-de-passe-solide
check "responsable sans double authentification : renvoyé vers son enrôlement" '[ "$(curl -s -o /dev/null -w "%{redirect_url}" -b "$M" "$BASE/m/sms/")" = "$BASE/account/mfa" ]'
sql "UPDATE users SET totp_enabled=TRUE, totp_secret='JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP' WHERE email='chloe@exemple.fr'" >/dev/null
rm -f "$M"; curl -s -o /dev/null -b "$M" -c "$M" "$BASE/login" -d email=chloe@exemple.fr -d password=une-phrase-de-passe-solide
next_step; curl -s -o /dev/null -b "$M" -c "$M" "$BASE/login/mfa" -d "code=$(totp JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP)"
check "responsable : consultation sans création" 'curl -s -b "$M" "$BASE/m/sms/" | grep -q "Colis Finance" && ! curl -s -b "$M" "$BASE/m/sms/" | grep -q "Nouvelle campagne" && [ "$(code -b "$M" "$BASE/m/sms/nouvelle")" = 403 ]'
check "sans session : renvoi vers la connexion" '[ "$(code "$BASE/m/sms/")" = 303 ] || [ "$(code "$BASE/m/sms/")" = 302 ]'
check "appel direct sans identité refusé par le satellite" '[ "$(code "${SATELLITE:-http://127.0.0.1:9300}/")" = 401 ]'

# Remise en état pour les tests suivants.
sql "UPDATE users SET totp_enabled=FALSE, totp_secret=NULL WHERE email='chloe@exemple.fr'" >/dev/null

exit $FAILED
