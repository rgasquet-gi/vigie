#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Modules satellites : passerelle, identité signée, événements, accès à l'API,
# activation par espace ; numéros de téléphone des comptes.
#
# Prérequis : instance où le test de fumée a tourné, lancée avec
#   JOBS_INTERVAL_SECONDS=1
#   EXTENSIONS='[{"slug":"sms","name":"Simulations SMS","url":"http://127.0.0.1:9200","menu":"SMS","roles":["admin","manager"],"events":["user.created"]},
#                {"slug":"hs","name":"Hors service","url":"http://127.0.0.1:9299"}]'
#   EXTENSION_SECRET_SMS=… EXTENSION_SECRET_HS=…
# et le satellite factice : python3 scripts/satellite-mock.py 9200 "$EXTENSION_SECRET_SMS" "$BASE"
# Usage : BASE=… PSQL=… SAT=http://127.0.0.1:9200 EXTENSION_SECRET_SMS=… scripts/satellites-test.sh
set -u

BASE="${BASE:-http://localhost:8080}"
PSQL="${PSQL:-psql postgres://vigie:vigie@localhost:5432/vigie}"
SAT="${SAT:-http://127.0.0.1:9200}"
SECRET="${EXTENSION_SECRET_SMS:?EXTENSION_SECRET_SMS requis}"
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
loc() { curl -s -o /dev/null -w '%{redirect_url}' "$@"; }

echo "Passerelle"
check "sans session : renvoi vers la connexion" '[ "$(loc "$BASE/m/sms/")" = "$BASE/login" ]'
page=$(a "$BASE/m/sms/")
check "fragment inséré dans la mise en page, identité vérifiée" 'grep -q "admin@exemple.fr · admin" <<<"$page" && grep -q "<title>Simulations SMS ·" <<<"$page" && grep -q "class=\"topbar\"" <<<"$page"'
check "entrée de menu du satellite" 'a "$BASE/" | grep -q "<a href=\"/m/sms/\">SMS</a>"'
check "satellite sans menu : pas d'entrée" '! a "$BASE/" | grep -q "/m/hs/"'
check "chemin public sans identité" '[ "$(curl -s "$BASE/m/sms/public/ping")" = "pong identite=non" ]'
a -o "$TMP/h" -H "Authorization: Bearer x" "$BASE/m/sms/headers"
check "ni cookie ni Authorization transmis ; espace et préfixe annoncés" 'python3 -c "import json,sys; h=json.load(open(sys.argv[1])); assert \"cookie\" not in h and \"authorization\" not in h, h; assert h[\"x-forwarded-prefix\"]==\"/m/sms\" and h[\"x-vigie-tenant\"] and h[\"x-vigie-identity\"] and h[\"x-vigie-base-url\"].startswith(\"http\")" "$TMP/h"'
check "redirection extérieure ramenée au satellite" '[ "$(loc -b "$A" "$BASE/m/sms/sortie")" = "$BASE/m/sms/" ]'
check "redirection interne réécrite" '[ "$(loc -b "$A" "$BASE/m/sms/interne")" = "$BASE/m/sms/liste" ]'
check "cookie du satellite écarté" '! a -D - -o /dev/null "$BASE/m/sms/cookie" | grep -qi "vigie_session=vol"'
check "remontée de dossier refusée" '[ "$(code -b "$A" --path-as-is "$BASE/m/sms/a/../../admin")" = 404 ] && [ "$(code -b "$A" "$BASE/m/sms/a/%2e%2e/b")" = 404 ]'
check "envoi de formulaire relayé avec l'identité" '[ "$(a "$BASE/m/sms/envoi" -d x=1)" = "post admin@exemple.fr x=1" ]'
check "satellite inconnu : 404" '[ "$(code -b "$A" "$BASE/m/inconnu/")" = 404 ]'
check "satellite injoignable : 502" '[ "$(code -b "$A" "$BASE/m/hs/")" = 502 ]'
HASH=$(sql "SELECT password_hash FROM users WHERE email='admin@exemple.fr'")
sql "UPDATE users SET password_hash='$HASH', role='learner', is_active=TRUE WHERE email='bob@exemple.fr'" >/dev/null
L="$TMP/l"; curl -s -o /dev/null -b "$L" -c "$L" "$BASE/login" -d email=bob@exemple.fr -d password=une-phrase-de-passe-solide
check "rôle non autorisé : 403 et pas d'entrée de menu" '[ "$(code -b "$L" "$BASE/m/sms/")" = 403 ] && ! curl -s -b "$L" "$BASE/" | grep -q "/m/sms/"'

echo "API et téléphone"
r=$(a "$BASE/admin/users" -d email=sms1@exemple.fr -d name=Sms -d department=Ventes --data-urlencode "phone=+33 6 12 34 56 78")
check "numéro normalisé à l'ajout" '[ "$(sql "SELECT phone FROM users WHERE email='"'"'sms1@exemple.fr'"'"'")" = "+33612345678" ]'
check "numéro sans indicatif refusé" 'a "$BASE/admin/users" -d email=sms2@exemple.fr -d name=X --data-urlencode "phone=06 12 34 56 78" | grep -q "format international"'
a -o /dev/null "$BASE/admin/users/import" --data-urlencode $'csv=email;nom;service;role;telephone\nsms3@exemple.fr;Trois;Ventes;learner;+32 470 12 34 56'
check "numéro importé (5ᵉ colonne)" '[ "$(sql "SELECT phone FROM users WHERE email='"'"'sms3@exemple.fr'"'"'")" = "+32470123456" ]'
a -o "$TMP/api" "$BASE/m/sms/api"
check "le satellite lit l'API avec sa signature" 'python3 -c "import json,sys; d=json.load(open(sys.argv[1])); assert any(u[\"phone\"]==\"+33612345678\" for u in d[\"data\"]), d" "$TMP/api"'
TS=$(date +%s)
check "signature invalide : 401" '[ "$(code -H "Authorization: Extension sms:$TS:abcdefghijklmnopqrst:$(printf 0%.0s $(seq 64))" "$BASE/api/v1/users")" = 401 ]'

echo "Événements"
sleep 3
check "événement user.created livré et signé" 'curl -s "$SAT/_events" | python3 -c "import json,sys; ev=json.load(sys.stdin); assert any(e[\"type\"]==\"user.created\" and e[\"data\"].get(\"email\")==\"sms1@exemple.fr\" for e in ev), ev"'
check "événements non souscrits ignorés" '[ "$(sql "SELECT count(*) FROM webhook_deliveries d JOIN events e ON e.id = d.event_id WHERE d.extension = '"'"'sms'"'"' AND e.type <> '"'"'user.created'"'"'")" = 0 ]'
check "satellite injoignable : livraison en attente de nouvel essai" '[ "$(sql "SELECT count(*) FROM webhook_deliveries WHERE extension = '"'"'hs'"'"' AND delivered_at IS NOT NULL")" = 0 ]'

echo "Activation par espace"
a -o /dev/null "$BASE/admin/modules" -d module=formation -d module=simulations -d module=boite_a_outils -d module=tableau_de_bord
check "satellite désactivé : 404, plus de menu" '[ "$(code -b "$A" "$BASE/m/sms/")" = 404 ] && ! a "$BASE/" | grep -q "/m/sms/"'
TENANT=$(sql "SELECT t.slug FROM tenants t JOIN users u ON u.tenant_id = t.id WHERE u.email = 'admin@exemple.fr'")
ext_auth() { python3 -c "import hmac,hashlib,secrets,sys,time; t=int(time.time()); n=secrets.token_urlsafe(18); print('Extension sms:%d:%s:%s' % (t, n, hmac.new(sys.argv[1].encode(), ('sms:%s:%d:%s' % (sys.argv[2], t, n)).encode(), hashlib.sha256).hexdigest()))" "$SECRET" "$TENANT"; }
check "satellite désactivé : API refusée" '[ "$(code -H "Authorization: $(ext_auth)" "$BASE/api/v1/me")" = 401 ]'
check "bascule visible dans l'administration" 'a "$BASE/admin/branding" | grep -q "value=\"ext:sms\""'
a -o /dev/null "$BASE/admin/modules" -d module=formation -d module=simulations -d module=boite_a_outils -d module=tableau_de_bord -d module=ext:sms -d module=ext:hs
check "réactivé, API acceptée" '[ "$(code -b "$A" "$BASE/m/sms/")" = 200 ] && [ "$(code -H "Authorization: $(ext_auth)" "$BASE/api/v1/me")" = 200 ]'
AUTH=$(ext_auth)
check "signature à usage unique : rejeu refusé" '[ "$(code -H "Authorization: $AUTH" "$BASE/api/v1/me")" = 200 ] && [ "$(code -H "Authorization: $AUTH" "$BASE/api/v1/me")" = 401 ]'
OLD=$(python3 -c "import hmac,hashlib,sys,time; t=int(time.time()); print('Extension sms:%d:%s' % (t, hmac.new(sys.argv[1].encode(), ('sms:%s:%d' % (sys.argv[2], t)).encode(), hashlib.sha256).hexdigest()))" "$SECRET" "$TENANT")
check "ancien format sans nonce refusé" '[ "$(code -H "Authorization: $OLD" "$BASE/api/v1/me")" = 401 ]'

exit $FAILED
