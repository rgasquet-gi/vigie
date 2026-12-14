#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Provisionnement SCIM 2.0 de bout en bout : requêtes au format d'Entra ID et
# d'Okta, cloisonnement entre espaces et garde-fous.
#
# Prérequis : instance où le test de fumée a tourné.
# Usage : BASE=… PSQL=… scripts/scim-test.sh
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
# scim <méthode> <chemin> [corps JSON] : écrit le corps dans $TMP/body, affiche le code HTTP.
scim() {
  local args=(-s -o "$TMP/body" -w '%{http_code}' -X "$1" -H "Authorization: Bearer $TOKEN" "$BASE/scim/v2$2")
  [ $# -ge 3 ] && args+=(-H 'Content-Type: application/scim+json' --data-binary "$3")
  curl "${args[@]}"
}
field() { python3 -c "import json,sys; d=json.load(open('$TMP/body')); print(eval(sys.argv[1]))" "$1"; }

ADMIN="$TMP/admin"
echo "Jeton"
curl -s -o /dev/null -b "$ADMIN" -c "$ADMIN" "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide
LAST_STEP=$(( $(date +%s) / 30 )); next_step
curl -s -o /dev/null -b "$ADMIN" -c "$ADMIN" "$BASE/login/mfa" -d "code=$(totp "$(sql "SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")")"
TOKEN=$(curl -s -b "$ADMIN" "$BASE/admin/scim/tokens" -d label=Entra | grep -o '<code class="break">[0-9a-f]\{64\}</code>' | sed 's/<[^>]*>//g')
check "jeton créé et affiché une fois" '[ ${#TOKEN} = 64 ] && ! curl -s -b "$ADMIN" "$BASE/admin/sso" | grep -q "$TOKEN"'
check "seule l'empreinte est stockée" '[ "$(sql "SELECT count(*) FROM scim_tokens WHERE token_hash = '"'"'$TOKEN'"'"'")" = 0 ]'

echo "Authentification"
check "sans jeton : 401" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/scim/v2/Users")" = 401 ]'
check "jeton invalide : 401" '[ "$(curl -s -o /dev/null -w "%{http_code}" -H "Authorization: Bearer $(printf "0%.0s" $(seq 64))" "$BASE/scim/v2/Users")" = 401 ]'
OTHER=$(sql "INSERT INTO tenants (slug, name) VALUES ('autre-scim', 'Autre') RETURNING id" | head -1)
OTOKEN=$(printf "f%.0s" $(seq 64))
sql "INSERT INTO scim_tokens (token_hash, tenant_id, label) VALUES (encode(sha256('$OTOKEN'::bytea), 'hex'), '$OTHER', 'x')" >/dev/null
check "jeton d'un autre espace : 401" '[ "$(curl -s -o /dev/null -w "%{http_code}" -H "Authorization: Bearer $OTOKEN" "$BASE/scim/v2/Users")" = 401 ]'
check "ServiceProviderConfig" '[ "$(scim GET /ServiceProviderConfig)" = 200 ] && [ "$(field "d[\"patch\"][\"supported\"]")" = True ]'
check "type de contenu application/scim+json" 'curl -sI -H "Authorization: Bearer $TOKEN" "$BASE/scim/v2/Users" | grep -qi "content-type: application/scim+json"'

echo "Création et lecture"
ENT='"urn:ietf:params:scim:schemas:extension:enterprise:2.0:User"'
code=$(scim POST /Users '{"schemas":["urn:ietf:params:scim:schemas:core:2.0:User",'"$ENT"'],"userName":"Gaelle.Roux@exemple.fr","externalId":"entra-1","active":true,"displayName":"Gaëlle Roux","name":{"givenName":"Gaëlle","familyName":"Roux"},"emails":[{"primary":true,"type":"work","value":"gaelle.roux@exemple.fr"}],'"$ENT"':{"department":"Juridique"},"roles":[{"value":"admin"}]}')
GID=$(field 'd["id"]')
check "utilisateur créé (201)" '[ "$code" = 201 ] && [ "$(field "d[\"userName\"]")" = gaelle.roux@exemple.fr ]'
check "service et identifiant externe enregistrés" '[ "$(sql "SELECT department || '"'"'|'"'"' || scim_external_id FROM users WHERE id='"'"'$GID'"'"'")" = "Juridique|entra-1" ]'
check "rôle jamais fixé par l'annuaire (collaborateur)" '[ "$(sql "SELECT role FROM users WHERE id='"'"'$GID'"'"'")" = learner ]'
check "doublon refusé (409)" '[ "$(scim POST /Users "{\"userName\":\"gaelle.roux@exemple.fr\"}")" = 409 ] && [ "$(field "d[\"scimType\"]")" = uniqueness ]'
check "userName non e-mail refusé (400)" '[ "$(scim POST /Users "{\"userName\":\"pas un email\"}")" = 400 ]'
check "JSON invalide (400)" '[ "$(scim POST /Users "{pas du json")" = 400 ]'
check "recherche par userName" '[ "$(scim GET "/Users?filter=userName%20eq%20%22GAELLE.ROUX@exemple.fr%22")" = 200 ] && [ "$(field "d[\"totalResults\"]")" = 1 ]'
check "recherche par externalId" '[ "$(scim GET "/Users?filter=externalId%20eq%20%22entra-1%22")" = 200 ] && [ "$(field "d[\"Resources\"][0][\"id\"]")" = "$GID" ]'
check "recherche sans résultat" '[ "$(scim GET "/Users?filter=userName%20eq%20%22personne@exemple.fr%22")" = 200 ] && [ "$(field "d[\"totalResults\"]")" = 0 ]'
check "filtre non pris en charge (400)" '[ "$(scim GET "/Users?filter=userName%20co%20%22a%22")" = 400 ]'
check "pagination (startIndex, count)" '[ "$(scim GET "/Users?startIndex=2&count=2")" = 200 ] && [ "$(field "d[\"itemsPerPage\"]")" = 2 ] && [ "$(field "d[\"startIndex\"]")" = 2 ]'
check "lecture par identifiant" '[ "$(scim GET "/Users/$GID")" = 200 ] && [ "$(field "d[\"name\"][\"formatted\"]")" = "Gaëlle Roux" ]'
check "identifiant inconnu (404)" '[ "$(scim GET "/Users/00000000-0000-4000-8000-000000000000")" = 404 ]'
OID=$(sql "INSERT INTO users (tenant_id, email, name) VALUES ('$OTHER', 'cache@autre.fr', 'Caché') RETURNING id" | head -1)
check "compte d'un autre espace invisible (404)" '[ "$(scim GET "/Users/$OID")" = 404 ] && [ "$(scim DELETE "/Users/$OID")" = 404 ]'
check "compte d'un autre espace absent des listes" '! (scim GET "/Users?count=200" >/dev/null; grep -q cache@autre.fr "$TMP/body")'

echo "Mises à jour"
check "PATCH façon Entra ID (sans chemin)" '[ "$(scim PATCH "/Users/$GID" "{\"schemas\":[\"urn:ietf:params:scim:api:messages:2.0:PatchOp\"],\"Operations\":[{\"op\":\"Replace\",\"value\":{\"active\":false}}]}")" = 200 ] && [ "$(sql "SELECT is_active FROM users WHERE id='"'"'$GID'"'"'")" = f ]'
code=$(scim PATCH "/Users/$GID" '{"schemas":["urn:ietf:params:scim:api:messages:2.0:PatchOp"],"Operations":[{"op":"replace","path":"active","value":"True"},{"op":"replace","path":"urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:department","value":"Direction"}]}')
check "PATCH avec chemins : réactivation et service" '[ "$code" = 200 ] && [ "$(sql "SELECT is_active || '"'"'|'"'"' || department FROM users WHERE id='"'"'$GID'"'"'")" = "true|Direction" ]'
check "PATCH sans schéma PatchOp (400)" '[ "$(scim PATCH "/Users/$GID" "{\"Operations\":[]}")" = 400 ]'
code=$(scim PUT "/Users/$GID" '{"schemas":["urn:ietf:params:scim:schemas:core:2.0:User"],"userName":"gaelle.roux@exemple.fr","displayName":"Gaëlle Roux-Martin","active":true}')
check "PUT : remplacement du nom" '[ "$code" = 200 ] && [ "$(sql "SELECT name FROM users WHERE id='"'"'$GID'"'"'")" = "Gaëlle Roux-Martin" ]'
check "PUT vers une adresse déjà prise (409)" '[ "$(scim PUT "/Users/$GID" "{\"userName\":\"admin@exemple.fr\"}")" = 409 ]'
code=$(scim POST /Users '{"userName":"xss@scim.exemple.fr","displayName":"<script>alert(1)</script>"}')
check "nom piégé stocké puis échappé à l'affichage" '[ "$code" = 201 ] && ! curl -s -b "$ADMIN" "$BASE/admin/users" | grep -q "<script>alert(1)"'

echo "Désactivation"
ALICE=$(sql "SELECT id FROM users WHERE email='alice@exemple.fr'")
A="$TMP/alice"; curl -s -o /dev/null -b "$A" -c "$A" "$BASE/login" -d email=alice@exemple.fr -d password=alice-phrase-solide
check "session d'Alice ouverte" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/")" = 200 ]'
check "DELETE : 204 et compte désactivé" '[ "$(scim DELETE "/Users/$ALICE")" = 204 ] && [ "$(sql "SELECT is_active FROM users WHERE id='"'"'$ALICE'"'"'")" = f ]'
check "sessions fermées à la désactivation" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/")" = 303 ]'
check "historique conservé (compte non supprimé)" '[ "$(sql "SELECT count(*) FROM users WHERE id='"'"'$ALICE'"'"'")" = 1 ]'
ADMINID=$(sql "SELECT id FROM users WHERE email='admin@exemple.fr'")
check "dernier administrateur : désactivation refusée (409)" '[ "$(scim DELETE "/Users/$ADMINID")" = 409 ] && [ "$(sql "SELECT is_active FROM users WHERE id='"'"'$ADMINID'"'"'")" = t ]'
check "rôle non modifiable par PATCH" '[ "$(scim PATCH "/Users/$GID" "{\"schemas\":[\"urn:ietf:params:scim:api:messages:2.0:PatchOp\"],\"Operations\":[{\"op\":\"replace\",\"path\":\"roles\",\"value\":\"admin\"}]}")" = 200 ] && [ "$(sql "SELECT role FROM users WHERE id='"'"'$GID'"'"'")" = learner ]'
check "actions journalisées" '[ "$(sql "SELECT count(*) FROM audit_log WHERE action LIKE '"'"'scim.%'"'"'")" -ge 6 ]'

echo "Révocation"
PREFIX=$(sql "SELECT left(token_hash, 12) FROM scim_tokens WHERE label='Entra'")
echo "Groupes"
PATCH='"urn:ietf:params:scim:api:messages:2.0:PatchOp"'
ALICE=$(sql "SELECT id FROM users WHERE email='alice@exemple.fr'")
ADMINID=$(sql "SELECT id FROM users WHERE email='admin@exemple.fr'")
FOREIGN=$(sql "INSERT INTO users (tenant_id, email, name, department) VALUES ('$OTHER', 'etranger@autre.fr', 'Étranger', 'X') RETURNING id" | head -1)
sql "UPDATE users SET role='learner', department='Finance' WHERE id='$ALICE'" >/dev/null
check "ressource Group annoncée" '[ "$(scim GET /ResourceTypes)" = 200 ] && grep -q "\"Group\"" "$TMP/body"'
code=$(scim POST /Groups '{"schemas":["urn:ietf:params:scim:schemas:core:2.0:Group"],"displayName":"SSI","externalId":"g-ssi","members":[{"value":"'"$GID"'"},{"value":"'"$FOREIGN"'"}]}')
SSI=$(field 'd["id"]')
check "groupe créé, membre d'un autre espace ignoré" '[ "$code" = 201 ] && [ "$(field "len(d[\"members\"])")" = 1 ]'
check "nom de groupe en double (409)" '[ "$(scim POST /Groups "{\"displayName\":\"SSI\"}")" = 409 ]'
check "groupe proposé dans l'administration" 'curl -s -b "$ADMIN" "$BASE/admin/sso" | grep -q "/admin/scim/groups/$SSI"'
curl -s -o /dev/null -b "$ADMIN" "$BASE/admin/scim/groups/$SSI" -d role=manager --data-urlencode "department=Sécurité"
check "association appliquée aux membres" '[ "$(sql "SELECT role || '"'"'|'"'"' || department FROM users WHERE id='"'"'$GID'"'"'")" = "manager|Sécurité" ]'
scim PATCH "/Groups/$SSI" '{"schemas":['"$PATCH"'],"Operations":[{"op":"add","path":"members","value":[{"value":"'"$ALICE"'"}]}]}' >/dev/null
check "membre ajouté (PATCH) : rôle et service appliqués" '[ "$(sql "SELECT role || '"'"'|'"'"' || department FROM users WHERE id='"'"'$ALICE'"'"'")" = "manager|Sécurité" ]'
scim PATCH "/Groups/$SSI" '{"schemas":['"$PATCH"'],"Operations":[{"op":"remove","path":"members[value eq \"'"$ALICE"'\"]"}]}' >/dev/null
check "membre retiré (format Entra ID), sans autre groupe : inchangé" '[ "$(sql "SELECT count(*) FROM scim_group_members WHERE user_id='"'"'$ALICE'"'"'")" = 0 ] && [ "$(sql "SELECT role FROM users WHERE id='"'"'$ALICE'"'"'")" = manager ]'
code=$(scim POST /Groups '{"displayName":"Administrateurs Vigie","members":[{"value":"'"$GID"'"}]}')
ADM=$(field 'd["id"]')
curl -s -o /dev/null -b "$ADMIN" "$BASE/admin/scim/groups/$ADM" -d role=admin
check "le rôle le plus élevé l'emporte" '[ "$(sql "SELECT role FROM users WHERE id='"'"'$GID'"'"'")" = admin ]'
check "filtre displayName et exclusion des membres" '[ "$(scim GET "/Groups?filter=displayName%20eq%20%22SSI%22&excludedAttributes=members")" = 200 ] && [ "$(field "d[\"totalResults\"]")" = 1 ] && [ "$(field "\"members\" in d[\"Resources\"][0]")" = False ]'
check "suppression du groupe : rôle recalculé" '[ "$(scim DELETE "/Groups/$ADM")" = 204 ] && [ "$(sql "SELECT role FROM users WHERE id='"'"'$GID'"'"'")" = manager ]'
sql "UPDATE users SET role='learner' WHERE id='$GID'" >/dev/null
code=$(scim POST /Groups '{"displayName":"Tout le monde","members":[{"value":"'"$ADMINID"'"}]}')
ALL=$(field 'd["id"]')
curl -s -o /dev/null -b "$ADMIN" "$BASE/admin/scim/groups/$ALL" -d role=learner
check "dernier administrateur jamais rétrogradé" '[ "$(sql "SELECT role FROM users WHERE id='"'"'$ADMINID'"'"'")" = admin ]'
check "rôle invalide refusé" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$ADMIN" "$BASE/admin/scim/groups/$ALL" -d role=superadmin)" = 400 ]'
scim DELETE "/Groups/$ALL" >/dev/null; scim DELETE "/Groups/$SSI" >/dev/null
sql "UPDATE users SET role='learner', department='Finance' WHERE id='$ALICE'" >/dev/null

curl -s -o /dev/null -b "$ADMIN" "$BASE/admin/scim/tokens/revoke" -d "prefix=$PREFIX"
check "jeton révoqué : 401" '[ "$(scim GET /Users)" = 401 ]'
sql "DELETE FROM tenants WHERE id='$OTHER'" >/dev/null

[ "$FAILED" = 0 ] && echo && echo "Tous les tests SCIM sont passés." || { echo; echo "Échec de tests SCIM."; exit 1; }
