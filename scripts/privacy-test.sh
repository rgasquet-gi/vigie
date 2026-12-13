#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Données personnelles : réglages de conservation, export, effacement et purge.
#
# Prérequis : instance où le test de fumée a tourné, lancée avec
# JOBS_INTERVAL_SECONDS=1 PURGE_INTERVAL_SECONDS=1.
# Usage : BASE=… PSQL=… scripts/privacy-test.sh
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
code() { curl -s -o /dev/null -w '%{http_code}' "$@"; }
TENANT=$(sql "SELECT tenant_id FROM users WHERE email='admin@exemple.fr'")
for n in 1 2 3; do a -o /dev/null "$BASE/admin/users" -d "email=rgpd$n@exemple.fr" -d "name=Personne $n" -d department=RGPD --data-urlencode "phone=+3360000010$n"; done
U1=$(sql "SELECT id FROM users WHERE email='rgpd1@exemple.fr'")
U2=$(sql "SELECT id FROM users WHERE email='rgpd2@exemple.fr'")
U3=$(sql "SELECT id FROM users WHERE email='rgpd3@exemple.fr'")

echo "Réglages"
check "conservation des journaux : 12 mois par défaut" 'a "$BASE/admin/privacy" | grep -q "<option value=\"12\" selected>"'
a -o /dev/null "$BASE/admin/privacy" -d erase=3 -d logs=6
check "réglages enregistrés et journalisés" '[ "$(sql "SELECT erase_inactive_months || '"'"'/'"'"'|| log_retention_months FROM tenants WHERE id='"'"'$TENANT'"'"'")" = "3/6" ] && [ "$(sql "SELECT count(*) FROM audit_log WHERE action='"'"'privacy.settings_updated'"'"'")" -ge 1 ]'
check "durée hors liste refusée" '[ "$(code -b "$A" "$BASE/admin/privacy" -d erase=5 -d logs=6)" = 400 ]'

echo "Effacement"
check "compte actif : effacement refusé" '[ "$(code -b "$A" -X POST "$BASE/admin/users/$U1/erase" -d confirm=on)" = 400 ]'
a -o /dev/null -X POST "$BASE/admin/users/$U1/deactivate"
check "date de désactivation tenue par la base" '[ -n "$(sql "SELECT deactivated_at FROM users WHERE id='"'"'$U1'"'"'")" ]'
a -o "$TMP/export.json" "$BASE/admin/users/$U1/export.json"
check "export des données (droit d'accès)" 'python3 -c "import json,sys; d=json.load(open(sys.argv[1])); assert d[\"profile\"][\"email\"]==\"rgpd1@exemple.fr\" and d[\"profile\"][\"phone\"]==\"+33600000101\"; [d[k] for k in (\"training\",\"simulations\",\"points\",\"audit_log\")]" "$TMP/export.json"'
check "confirmation exigée" '[ "$(code -b "$A" "$BASE/admin/users/$U1/erase" -d confirm=)" = 400 ]'
a -o /dev/null -X POST "$BASE/admin/users/$U1/erase" -d confirm=on
check "compte et données supprimés" '[ "$(sql "SELECT count(*) FROM users WHERE id='"'"'$U1'"'"'")" = 0 ]'
check "adresse retirée des journaux et des événements" '[ "$(sql "SELECT count(*) FROM audit_log WHERE detail::text LIKE '"'"'%rgpd1@exemple.fr%'"'"'")" = 0 ] && [ "$(sql "SELECT count(*) FROM events WHERE payload::text LIKE '"'"'%rgpd1@exemple.fr%'"'"'")" = 0 ]'
check "événement user.erased publié" '[ "$(sql "SELECT count(*) FROM events WHERE type='"'"'user.erased'"'"' AND payload->>'"'"'user_id'"'"'='"'"'$U1'"'"'")" = 1 ]'
a -o /dev/null -X POST "$BASE/admin/users/$U3/deactivate"
sql "UPDATE users SET is_active = TRUE WHERE id='$U3'" >/dev/null
check "réactivation : date effacée" '[ -z "$(sql "SELECT deactivated_at FROM users WHERE id='"'"'$U3'"'"'")" ]'

echo "Purge automatique"
a -o /dev/null -X POST "$BASE/admin/users/$U2/deactivate"
sql "UPDATE users SET deactivated_at = now() - interval '4 months' WHERE id='$U2'" >/dev/null
sql "INSERT INTO audit_log (tenant_id, action, detail, created_at) VALUES ('$TENANT', 'test.ancien', '{}', now() - interval '7 months')" >/dev/null
sql "INSERT INTO events (tenant_id, type, payload, created_at) VALUES ('$TENANT', 'test.ancien', '{}', now() - interval '7 months')" >/dev/null
sql "INSERT INTO audit_log (tenant_id, action, detail, created_at) VALUES ('$TENANT', 'test.recent', '{}', now() - interval '5 months')" >/dev/null
for _ in $(seq 1 20); do [ "$(sql "SELECT count(*) FROM users WHERE id='$U2'")" = 0 ] && break; sleep 0.5; done
sleep 1
check "compte désactivé depuis plus de 3 mois effacé" '[ "$(sql "SELECT count(*) FROM users WHERE id='"'"'$U2'"'"'")" = 0 ]'
check "journaux et événements de plus de 6 mois supprimés" '[ "$(sql "SELECT count(*) FROM audit_log WHERE action='"'"'test.ancien'"'"'")" = 0 ] && [ "$(sql "SELECT count(*) FROM events WHERE type='"'"'test.ancien'"'"'")" = 0 ]'
check "journaux récents conservés" '[ "$(sql "SELECT count(*) FROM audit_log WHERE action='"'"'test.recent'"'"'")" = 1 ]'
check "compte réactivé conservé" '[ "$(sql "SELECT count(*) FROM users WHERE id='"'"'$U3'"'"'")" = 1 ]'
a -o /dev/null "$BASE/admin/privacy" -d erase= -d logs=12

exit $FAILED
