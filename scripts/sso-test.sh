#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Authentification unique OIDC de bout en bout, avec le fournisseur factice
# scripts/oidc-mock.py, et attaques sur le flux (state, nonce, signature…).
#
# Prérequis : instance où le test de fumée a tourné, lancée avec
# OIDC_ALLOW_HTTP=true OIDC_ALLOW_PRIVATE_NETWORKS=true, et le fournisseur :
#   python3 scripts/oidc-mock.py 9000
# Usage : BASE=… PSQL=… IDP=http://127.0.0.1:9000 scripts/sso-test.sh
set -u

BASE="${BASE:-http://localhost:8080}"
PSQL="${PSQL:-psql postgres://vigie:vigie@localhost:5432/vigie}"
IDP="${IDP:-http://127.0.0.1:9000}"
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
# Identité que le fournisseur renverra à la prochaine connexion.
next_identity() { curl -s -o /dev/null "$IDP/_next" "$@"; }
# Parcours complet ; affiche la redirection finale de Vigie.
sso_login() {
  local jar=$1 authorize callback
  authorize=$(curl -s -b "$jar" -c "$jar" -o /dev/null -w '%{redirect_url}' "$BASE/sso/login")
  callback=$(curl -s -o /dev/null -w '%{redirect_url}' "$authorize")
  curl -s -b "$jar" -c "$jar" -o /dev/null -w '%{redirect_url}' "$callback"
}
ok_login() { [[ "$1" == "$BASE/" ]]; }

ADMIN="$TMP/admin"
echo "Configuration"
curl -s -o /dev/null -b "$ADMIN" -c "$ADMIN" "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide
LAST_STEP=$(( $(date +%s) / 30 )); next_step
curl -s -o /dev/null -b "$ADMIN" -c "$ADMIN" "$BASE/login/mfa" -d "code=$(totp "$(sql "SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")")"
check "SSO inactif : /sso/login introuvable" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/sso/login")" = 404 ]'
check "émetteur injoignable refusé à l'activation" 'curl -s -b "$ADMIN" "$BASE/admin/sso" -d enabled=on -d issuer=http://127.0.0.1:9 -d client_id=vigie -d client_secret=x -d auto_create=on -d button_label=SSO | grep -q "Découverte OIDC impossible"'
out=$(curl -s -b "$ADMIN" "$BASE/admin/sso" -d enabled=on -d "issuer=$IDP" -d client_id=vigie -d client_secret=secret-de-test -d auto_create=on -d allowed_domains=exemple.fr -d "button_label=Connexion Acme")
check "SSO activé" 'grep -q "Authentification unique activée" <<<"$out"'
check "adresse de retour affichée" 'grep -q "$BASE/sso/callback" <<<"$out"'
check "secret jamais réaffiché" '! curl -s -b "$ADMIN" "$BASE/admin/sso" | grep -q "secret-de-test"'
check "bouton sur la page de connexion" 'curl -s "$BASE/login" | grep -q "Connexion Acme"'

echo "Connexion et comptes"
next_identity -d sub=u-new -d email=nouveau@exemple.fr -d "name=Noé Nouveau"
J="$TMP/new"; r=$(sso_login "$J")
check "première connexion : compte créé" 'ok_login "$r" && [ "$(sql "SELECT role || '"'"'|'"'"' || external_id FROM users WHERE email='"'"'nouveau@exemple.fr'"'"'")" = "learner|oidc|u-new" ]'
check "session ouverte" 'curl -s -b "$J" "$BASE/" | grep -q "Noé Nouveau"'
next_identity -d sub=u-alice -d email=alice@exemple.fr
r=$(sso_login "$TMP/alice")
check "compte existant associé par son adresse" 'ok_login "$r" && [ "$(sql "SELECT external_id FROM users WHERE email='"'"'alice@exemple.fr'"'"'")" = "oidc|u-alice" ]'
next_identity -d sub=u-alice -d email=autre-adresse@exemple.fr
r=$(sso_login "$TMP/alice2")
check "identité reconnue même si l'adresse change" 'ok_login "$r" && curl -s -b "$TMP/alice2" "$BASE/" | grep -q "Alice"'
next_identity -d sub=u-intrus -d email=alice@exemple.fr
check "adresse déjà associée à une autre identité : refus" '[[ "$(sso_login "$TMP/intrus")" == *"sso=inconnu" ]]'
next_identity -d sub=u-nv -d email=nonverif@exemple.fr -d email_verified=false
check "adresse non vérifiée refusée" '[[ "$(sso_login "$TMP/nv")" == *"sso=non-verifie" ]]'
next_identity -d sub=u-dom -d email=quelquun@ailleurs.fr
check "domaine non autorisé refusé" '[[ "$(sso_login "$TMP/dom")" == *"sso=domaine" ]]'
check "aucun compte créé pour les refus" '[ "$(sql "SELECT count(*) FROM users WHERE email IN ('"'"'nonverif@exemple.fr'"'"','"'"'quelquun@ailleurs.fr'"'"')")" = 0 ]'
sql "UPDATE users SET is_active = FALSE WHERE email='nouveau@exemple.fr'" >/dev/null
next_identity -d sub=u-new -d email=nouveau@exemple.fr
check "compte désactivé refusé" '[[ "$(sso_login "$TMP/dis")" == *"sso=desactive" ]]'

echo "Attaques sur le flux"
for t in nonce signature audience expired; do
  next_identity -d sub=u-alice -d email=alice@exemple.fr -d tamper=$t
  check "jeton falsifié ($t) refusé" '[[ "$(sso_login "$TMP/t-$t")" == *"sso=echec" ]] && [ "$(curl -s -o /dev/null -w "%{http_code}" -b "$TMP/t-$t" "$BASE/")" = 303 ]'
done
next_identity -d sub=u-alice -d email=alice@exemple.fr
R="$TMP/replay"
AUTH=$(curl -s -b "$R" -c "$R" -o /dev/null -w '%{redirect_url}' "$BASE/sso/login")
CB=$(curl -s -o /dev/null -w '%{redirect_url}' "$AUTH")
check "PKCE et state présents dans la demande" '[[ "$AUTH" == *code_challenge_method=S256* && "$AUTH" == *state=* && "$AUTH" == *nonce=* ]]'
check "retour sans le cookie du navigateur refusé (fixation de login)" '[[ "$(curl -s -o /dev/null -w "%{redirect_url}" "$CB")" == *"sso=echec" ]]'
AUTH=$(curl -s -b "$R" -c "$R" -o /dev/null -w '%{redirect_url}' "$BASE/sso/login")
CB=$(curl -s -o /dev/null -w '%{redirect_url}' "$AUTH")
cp "$R" "$R.copie"
check "retour légitime accepté" 'ok_login "$(curl -s -b "$R" -c "$R" -o /dev/null -w "%{redirect_url}" "$CB")"'
check "rejeu du retour refusé" '[[ "$(curl -s -b "$R.copie" -o /dev/null -w "%{redirect_url}" "$CB")" == *"sso=echec" ]]'
check "state modifié refusé" '[[ "$(curl -s -b "$R.copie" -o /dev/null -w "%{redirect_url}" "${CB%state=*}state=falsifie")" == *"sso=echec" ]]'
check "erreur du fournisseur gérée" '[[ "$(curl -s -o /dev/null -w "%{redirect_url}" "$BASE/sso/callback?error=access_denied")" == *"sso=echec" ]]'
check "message d'erreur fixe (pas de reflet)" '! curl -s "$BASE/login?sso=%3Cscript%3E" | grep -q "<script>"'

echo "Rôles privilégiés et réglages"
next_identity -d sub=u-admin -d email=admin@exemple.fr
A="$TMP/admin-sso"; sso_login "$A" >/dev/null
check "administrateur par SSO : MFA confiée au fournisseur" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/admin/users")" = 200 ]'
curl -s -o /dev/null -b "$ADMIN" "$BASE/admin/sso" -d enabled=on -d "issuer=$IDP" -d client_id=vigie -d auto_create= -d allowed_domains=exemple.fr -d "button_label=Connexion Acme"
next_identity -d sub=u-jamais-vu -d email=jamais-vu@exemple.fr
check "sans création automatique, identité inconnue refusée" '[[ "$(sso_login "$TMP/unk")" == *"sso=inconnu" ]]'
check "secret conservé quand le champ reste vide" '[ "$(sql "SELECT client_secret FROM tenant_sso")" = secret-de-test ]'
curl -s -o /dev/null -b "$ADMIN" "$BASE/admin/sso" -d "issuer=$IDP" -d client_id=vigie -d "button_label=Connexion Acme"
check "SSO désactivé : bouton retiré" '! curl -s "$BASE/login" | grep -q "Connexion Acme"'
check "connexions SSO journalisées" '[ "$(sql "SELECT count(*) FROM audit_log WHERE action='"'"'auth.sso_login'"'"'")" -ge 4 ]'

[ "$FAILED" = 0 ] && echo && echo "Tous les tests SSO sont passés." || { echo; echo "Échec de tests SSO."; exit 1; }
