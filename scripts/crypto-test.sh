#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Chiffrement au repos des secrets : migration des valeurs en clair, rotation
# de clé, refus de démarrer sans la bonne clé.
#
# Le script redémarre lui-même Vigie : à lancer en dernier (les secrets
# restent chiffrés ensuite). Prérequis : base où le test de fumée a tourné.
# Usage : BASE=… PSQL=… VIGIE_BIN=./target/debug/vigie scripts/crypto-test.sh
set -u

BASE="${BASE:-http://localhost:8080}"
PSQL="${PSQL:-psql postgres://vigie:vigie@localhost:5432/vigie}"
VIGIE_BIN="${VIGIE_BIN:-./target/debug/vigie}"
TMP="$(mktemp -d)"
trap 'pkill -x -f "$VIGIE_BIN" 2>/dev/null; rm -rf "$TMP"' EXIT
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
# Démarre Vigie avec les variables données ; renvoie 0 s'il répond.
start() {
  pkill -x -f "$VIGIE_BIN" 2>/dev/null; sleep 1
  env "$@" "$VIGIE_BIN" > "$TMP/vigie.log" 2>&1 &
  for _ in $(seq 1 20); do
    curl -sf "$BASE/health" >/dev/null && return 0
    kill -0 $! 2>/dev/null || return 1
    sleep 0.5
  done
  return 1
}
login() {
  rm -f "$TMP/a"
  curl -s -o /dev/null -b "$TMP/a" -c "$TMP/a" "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide
  next_step
  curl -s -o /dev/null -w '%{redirect_url}' -b "$TMP/a" -c "$TMP/a" "$BASE/login/mfa" -d "code=$(totp "$SECRET")" > "$TMP/r"
}
# Pas de sous-shell : next_step doit retenir le dernier pas TOTP consommé.
logged_in() { login; [ "$(cat "$TMP/r")" = "$BASE/" ]; }
encrypted() { [ "$(sql "SELECT count(*) FROM $1 WHERE $2 IS NOT NULL AND $2 NOT LIKE 'enc:v1:%'")" = 0 ] && [ "$(sql "SELECT count(*) FROM $1 WHERE $2 LIKE 'enc:v1:%'")" -ge 1 ]; }

SECRET=$(sql "SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")
TENANT=$(sql "SELECT tenant_id FROM users WHERE email='admin@exemple.fr'")
# Un secret de chaque sorte, en clair, comme avant cette version.
sql "INSERT INTO webhooks (tenant_id, url, format, secret, event_types) VALUES ('$TENANT', 'https://exemple.fr/crypto', 'vigie', 'secret-webhook-en-clair', '{}')" >/dev/null
sql "INSERT INTO tenant_sso (tenant_id, enabled, issuer, client_id, client_secret, allowed_domains, auto_create, button_label) VALUES ('$TENANT', FALSE, 'https://idp.exemple.fr', 'vigie', 'secret-oidc-en-clair', '', FALSE, 'SSO') ON CONFLICT (tenant_id) DO NOTHING" >/dev/null
LAST_STEP=$(( $(date +%s) / 30 ))
K1=$(openssl rand -base64 32); K2=$(openssl rand -base64 32)

echo "Migration"
check "clé invalide refusée au démarrage" '! start SECRETS_KEY=courte && grep -q "SECRETS_KEY : " "$TMP/vigie.log"'
check "démarrage avec la clé" 'start SECRETS_KEY="$K1"'
check "graines TOTP chiffrées" 'encrypted users totp_secret'
check "secrets OIDC et webhooks chiffrés" 'encrypted tenant_sso client_secret && encrypted webhooks secret && ! sql "SELECT secret FROM webhooks" | grep -q en-clair'
check "connexion MFA inchangée" 'logged_in'
check "formulaire SSO : secret toujours présent" 'curl -s -b "$TMP/a" "$BASE/admin/sso" | grep -q "Un secret est enregistré"'

echo "Rotation"
BEFORE=$(sql "SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")
check "redémarrage avec nouvelle clé et ancienne clé" 'start SECRETS_KEY="$K2" SECRETS_KEY_PREVIOUS="$K1"'
check "valeurs rechiffrées avec la nouvelle clé" '[ "$(sql "SELECT totp_secret FROM users WHERE email='"'"'admin@exemple.fr'"'"'")" != "$BEFORE" ] && encrypted users totp_secret'
check "connexion MFA après rotation" 'logged_in'

echo "Mauvaise clé"
check "ancienne clé seule : démarrage refusé" '! start SECRETS_KEY="$K1" && grep -q "déchiffrement impossible" "$TMP/vigie.log"'
check "sans clé : démarrage refusé" '! start && grep -q "SECRETS_KEY absente" "$TMP/vigie.log"'
check "redémarrage avec la bonne clé" 'start SECRETS_KEY="$K2" && logged_in'

exit $FAILED
