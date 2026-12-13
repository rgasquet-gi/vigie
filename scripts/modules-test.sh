#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Modules activables par espace et offre fixée par un revendeur.
# Prérequis : instance où le test de fumée a tourné.
# Usage : BASE=… PSQL=… scripts/modules-test.sh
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
code() { curl -s -o /dev/null -w '%{http_code}' -b "$A" "$@"; }
a -o /dev/null "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide
LAST_STEP=$(( $(date +%s) / 30 )); next_step
a -o /dev/null "$BASE/login/mfa" -d "code=$(totp "$(sql "SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")")"

echo "Modules de l'espace"
check "tous les modules actifs par défaut" 'a "$BASE/admin/branding" | grep -c "name=\"module\" value=\"[a-z_]*\" checked" | grep -q 4'
a -o /dev/null "$BASE/admin/modules" -d module=formation -d module=boite_a_outils -d module=tableau_de_bord
check "simulations désactivées : pages introuvables" '[ "$(code "$BASE/phishing")" = 404 ] && [ "$(code "$BASE/phishing/qr")" = 404 ]'
check "simulations retirées du menu et de l'accueil" '! a "$BASE/" | grep -q "href=\"/phishing\""'
check "les autres modules restent accessibles" '[ "$(code "$BASE/training")" = 200 ] && [ "$(code "$BASE/dashboard")" = 200 ]'
check "suivi des clics des campagnes passées inchangé" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/t/c/$(printf "e%.0s" $(seq 64))")" = 404 ]'
a -o /dev/null "$BASE/admin/modules" -d module=simulations -d module=boite_a_outils -d module=tableau_de_bord
check "formation désactivée : formation, progression et parcours introuvables" '[ "$(code "$BASE/training")" = 404 ] && [ "$(code "$BASE/progression")" = 404 ] && [ "$(code "$BASE/admin/assignments")" = 404 ]'
check "formation retirée de l'accueil" '! a "$BASE/" | grep -q "Tous les modules"'
check "simulations de nouveau actives" '[ "$(code "$BASE/phishing")" = 200 ]'
check "code de module inconnu ignoré" 'a -o /dev/null "$BASE/admin/modules" -d module=formation -d module=inconnu -d module=simulations -d module=boite_a_outils -d module=tableau_de_bord; [ "$(sql "SELECT disabled_modules FROM tenants WHERE slug='"'"'default'"'"'")" = "{}" ]'
check "modification journalisée" '[ "$(sql "SELECT count(*) FROM audit_log WHERE action='"'"'admin.modules_updated'"'"'")" -ge 3 ]'

echo "Offre d'un espace client"
sql "UPDATE tenants SET is_reseller = TRUE WHERE slug='default'" >/dev/null
PARENT=$(sql "SELECT id FROM tenants WHERE slug='default'")
CHILD=$(sql "INSERT INTO tenants (parent_id, slug, name) VALUES ('$PARENT', 'client-mod', 'Client') RETURNING id" | head -1)
sql "INSERT INTO tenant_domains (tenant_id, domain, verified) VALUES ('$CHILD', 'client-mod.test', TRUE)" >/dev/null
a -o /dev/null "$BASE/admin/tenants/client-mod/modules" -d module=formation
check "offre enregistrée" '[ "$(sql "SELECT licensed_modules FROM tenants WHERE id='"'"'$CHILD'"'"'")" = "{formation}" ]'
check "module hors offre introuvable chez le client" '[ "$(curl -s -o /dev/null -w "%{http_code}" -H "Host: client-mod.test" "$BASE/toolkit")" = 404 ] && [ "$(curl -s -o /dev/null -w "%{http_code}" -H "Host: client-mod.test" "$BASE/phishing")" = 404 ]'
check "module de l'offre disponible chez le client" '[ "$(curl -s -o /dev/null -w "%{http_code}" -H "Host: client-mod.test" "$BASE/training")" = 303 ]'
a -o /dev/null "$BASE/admin/tenants/client-mod/modules" -d module=formation -d module=simulations -d module=boite_a_outils -d module=tableau_de_bord
check "offre complète : aucune restriction" '[ -z "$(sql "SELECT licensed_modules FROM tenants WHERE id='"'"'$CHILD'"'"'")" ]'
check "espace d'un autre revendeur : 404" '[ "$(code -X POST "$BASE/admin/tenants/default/modules" -d module=formation)" = 404 ]'
sql "DELETE FROM tenants WHERE id='$CHILD'; UPDATE tenants SET is_reseller = FALSE WHERE slug='default'" >/dev/null

[ "$FAILED" = 0 ] && echo && echo "Tous les tests des modules sont passés." || { echo; echo "Échec de tests des modules."; exit 1; }
