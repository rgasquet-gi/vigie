#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Double authentification : QR code d'enrôlement, codes de secours,
# réinitialisation par un administrateur.
#
# Prérequis : instance où le test de fumée a tourné.
# Usage : BASE=… PSQL=… scripts/mfa-test.sh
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
ADMIN_SECRET=$(sql "SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")
A="$TMP/admin"; a() { curl -s -b "$A" -c "$A" "$@"; }
login_admin() {
  rm -f "$A"
  a -o /dev/null "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide
}
codes_of() { grep -o '<li><code>[a-z0-9-]*</code></li>' <<<"$1" | sed 's/<[^>]*>//g'; }

echo "Codes de secours"
login_admin; LAST_STEP=$(( $(date +%s) / 30 )); next_step
a -o /dev/null "$BASE/login/mfa" -d "code=$(totp "$ADMIN_SECRET")"
check "codes délivrés à l'activation (10 restants)" 'a "$BASE/account/mfa" | grep -q "Codes de secours restants : <strong>10</strong>"'
check "régénération refusée sans code valide" 'a "$BASE/account/mfa/recovery" -d code=000000 | grep -q "Code invalide"'
OLD=$(sql "SELECT string_agg(code_hash, ',') FROM mfa_recovery_codes WHERE user_id = (SELECT id FROM users WHERE email='admin@exemple.fr')")
next_step
page=$(a "$BASE/account/mfa/recovery" -d "code=$(totp "$ADMIN_SECRET")")
CODES=$(codes_of "$page")
check "dix nouveaux codes affichés une fois, anciens révoqués" '[ "$(wc -l <<<"$CODES")" = 10 ] && [ "$(sql "SELECT count(*) FROM mfa_recovery_codes WHERE code_hash = ANY(string_to_array('"'"'$OLD'"'"', '"'"','"'"'))")" = 0 ] && ! a "$BASE/account/mfa" | grep -q "<li><code>"'
check "codes stockés hachés" '! sql "SELECT code_hash FROM mfa_recovery_codes" | grep -q "$(head -1 <<<"$CODES")"'
FIRST=$(head -1 <<<"$CODES")
login_admin
r=$(a -o /dev/null -w '%{http_code} %{redirect_url}' "$BASE/login/mfa" -d "code=$(tr a-z A-Z <<<"${FIRST//-/}")")
check "connexion avec un code de secours (casse et tirets indifférents)" '[[ "$r" == "303 $BASE/account/mfa" ]] && a "$BASE/account/mfa" | grep -q "restants : <strong>9</strong>"'
check "événement journalisé" '[ "$(sql "SELECT count(*) FROM audit_log WHERE action = '"'"'auth.mfa_recovery_used'"'"'")" -ge 1 ]'
login_admin
check "code déjà utilisé refusé" 'a "$BASE/login/mfa" -d "code=$FIRST" | grep -q "Code invalide"'
next_step; a -o /dev/null "$BASE/login/mfa" -d "code=$(totp "$ADMIN_SECRET")"

echo "Enrôlement et réinitialisation"
HASH=$(sql "SELECT password_hash FROM users WHERE email='admin@exemple.fr'")
sql "UPDATE users SET password_hash='$HASH', is_active=TRUE, totp_enabled=FALSE, totp_secret=NULL WHERE email='bob@exemple.fr'" >/dev/null
B="$TMP/b"; b() { curl -s -b "$B" -c "$B" "$@"; }
b -o /dev/null "$BASE/login" -d email=bob@exemple.fr -d password=une-phrase-de-passe-solide
setup=$(b "$BASE/account/mfa")
check "QR code d'enrôlement affiché" 'grep -q "<svg class=\"qr\"" <<<"$setup" && grep -q "QR code d" <<<"$setup"'
BOB_SECRET=$(grep -o '<code class="secret">[A-Z2-7]*' <<<"$setup" | sed 's/.*>//')
next_step
check "activation : codes de secours délivrés" '[ "$(codes_of "$(b "$BASE/account/mfa" -d "code=$(totp "$BOB_SECRET")")" | wc -l)" = 10 ]'
BOB=$(sql "SELECT id FROM users WHERE email='bob@exemple.fr'")
ME=$(sql "SELECT id FROM users WHERE email='admin@exemple.fr'")
check "bouton de réinitialisation proposé" 'a "$BASE/admin/users" | grep -q "/admin/users/$BOB/mfa-reset"'
a -o /dev/null "$BASE/admin/users/$BOB/mfa-reset" -X POST
check "réinitialisation : MFA, codes et sessions effacés" '[ "$(sql "SELECT totp_enabled::text || coalesce(totp_secret, '"'"'-'"'"') FROM users WHERE id='"'"'$BOB'"'"'")" = "false-" ] && [ "$(sql "SELECT count(*) FROM mfa_recovery_codes WHERE user_id='"'"'$BOB'"'"'")" = 0 ] && [ "$(sql "SELECT count(*) FROM sessions WHERE user_id='"'"'$BOB'"'"'")" = 0 ]'
check "pas de réinitialisation de son propre compte" '[ "$(a -o /dev/null -w "%{http_code}" -X POST "$BASE/admin/users/$ME/mfa-reset")" = 400 ] && [ "$(sql "SELECT totp_enabled FROM users WHERE id='"'"'$ME'"'"'")" = t ]'
check "action journalisée" '[ "$(sql "SELECT count(*) FROM audit_log WHERE action = '"'"'admin.user_mfa_reset'"'"'")" = 1 ]'

exit $FAILED
