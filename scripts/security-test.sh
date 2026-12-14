#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Tests de sécurité de non-régression : rejoue les attaques de l'audit de
# décembre 2026 (docs/src/reference/audit.md) et vérifie qu'elles échouent.
#
# Instance vierge, lancée avec DEFAULT_TENANT_IS_RESELLER=true,
# DOMAIN_VERIFICATION=dns et SECURE_COOKIES=false.
# Usage : BASE=http://localhost:8080 PSQL="psql <url>" scripts/security-test.sh
# Pas de pipefail : voir scripts/smoke-test.sh.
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
HOST="${BASE#*://}"

totp() {
  python3 - "$1" <<'PY'
import base64, hmac, hashlib, struct, sys, time
key = base64.b32decode(sys.argv[1] + "=" * (-len(sys.argv[1]) % 8))
h = hmac.new(key, struct.pack(">Q", int(time.time()) // 30), hashlib.sha1).digest()
o = h[-1] & 15
print("%06d" % ((struct.unpack(">I", h[o:o + 4])[0] & 0x7fffffff) % 1000000))
PY
}
# Un code TOTP ne sert qu'une fois (anti-rejeu) : avant chaque code, attendre
# un pas de temps neuf. À appeler hors de $(...) pour conserver LAST_STEP.
LAST_STEP=0
next_step() {
  while [ "$(( $(date +%s) / 30 ))" -le "$LAST_STEP" ]; do sleep 1; done
  LAST_STEP=$(( $(date +%s) / 30 ))
}
# Requêtes « navigateur » : en-têtes qu'envoie un navigateur pour une même origine.
c()    { local jar=$1; shift; curl -s -b "$jar" -c "$jar" -H "Origin: $BASE" -H "Sec-Fetch-Site: same-origin" "$@"; }
code() { local jar=$1; shift; curl -s -o /dev/null -w '%{http_code}' -b "$jar" -c "$jar" -H "Origin: $BASE" -H "Sec-Fetch-Site: same-origin" "$@"; }

ADMIN="$TMP/admin"
# Active un compte à partir de la page qui affiche son lien d'invitation (MAIL_MODE=log).
# activate <html> <mot de passe> [Host]
activate() {
  local link; link=$(grep -o '/invitation/[0-9a-f]\{64\}' <<<"$1" | head -1)
  [ -n "$link" ] || return 1
  curl -s -o /dev/null -H "Host: ${3:-$HOST}" -H "Origin: http://${3:-$HOST}" "$BASE$link" -d "password=$2" -d "confirm=$2"
  echo "$link"
}

echo "Préparation"
c "$ADMIN" "$BASE/register" -d name=Admin -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide -o /dev/null
c "$ADMIN" "$BASE/account/mfa" -o /dev/null
SECRET=$(sql "SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")
next_step
c "$ADMIN" "$BASE/account/mfa" -d "code=$(totp "$SECRET")" | grep -q "est activée" && pass "administrateur avec MFA" || { fail "préparation"; exit 1; }

echo "V6, V8 · En-têtes de sécurité"
H=$(curl -sI "$BASE/login")
check "Content-Security-Policy sans unsafe-inline" '[[ "$H" == *"content-security-policy: default-src '"'"'none'"'"'"* && "$H" != *unsafe-inline* ]]'
check "anti-clickjacking (frame-ancestors, X-Frame-Options)" 'grep -qi "x-frame-options: DENY" <<<"$H" && grep -qi "frame-ancestors '"'"'none'"'"'" <<<"$H"'
check "X-Content-Type-Options: nosniff" 'grep -qi "x-content-type-options: nosniff" <<<"$H"'
check "Referrer-Policy: same-origin sur la page pédagogique" 'curl -sI "$BASE/t/c/$(printf "a%.0s" $(seq 64))" | grep -qi "referrer-policy: same-origin"'
check "Permissions-Policy présente" 'grep -qi "permissions-policy:" <<<"$H"'
check "COOP et COEP présents" 'grep -qi "cross-origin-opener-policy: same-origin" <<<"$H" && grep -qi "cross-origin-embedder-policy: credentialless" <<<"$H"'
check "aucun style ni script en ligne sur l'accueil" '! c "$ADMIN" "$BASE/" | grep -qE "style=|<style|<script>|onclick="'

echo "V5 · Requêtes intersites"
check "Origin étranger refusé (403)" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$ADMIN" -H "Origin: https://attaquant.example" "$BASE/admin/users" -d email=p1@exemple.fr -d name=P1)" = 403 ]'
check "Sec-Fetch-Site: cross-site refusé" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$ADMIN" -H "Sec-Fetch-Site: cross-site" "$BASE/admin/users" -d email=p2@exemple.fr -d name=P2)" = 403 ]'
check "Sec-Fetch-Site: same-site (sous-domaine voisin) refusé" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$ADMIN" -H "Sec-Fetch-Site: same-site" "$BASE/admin/users" -d email=p3@exemple.fr -d name=P3)" = 403 ]'
check "Origin « null » refusé" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$ADMIN" -H "Origin: null" "$BASE/logout" -X POST)" = 403 ]'
check "aucun compte créé par ces requêtes" '[ "$(sql "SELECT count(*) FROM users WHERE email LIKE '"'"'p_@exemple.fr'"'"'")" = 0 ]'
check "même origine acceptée" '[ "$(code "$ADMIN" "$BASE/admin/users" -d email=legit@exemple.fr -d name=Legit)" = 200 ]'

echo "V1 · Espaces clients"
OUT=$(c "$ADMIN" "$BASE/admin/tenants" -d name=Client -d slug=client -d domain=securite.client.test -d admin_name=Claire -d admin_email=claire@client.test)
CPW=client-phrase-de-passe-solide
CLINK=$(activate "$OUT" "$CPW")
check "l'administrateur du client est créé et invité avec l'espace" '[ -n "$CLINK" ] && [ "$(sql "SELECT count(*) FROM users u JOIN tenants t ON t.id=u.tenant_id WHERE t.slug='"'"'client'"'"' AND u.role='"'"'admin'"'"'")" = 1 ]'
check "le domaine du client n'est pas actif avant vérification" '[ "$(sql "SELECT verified FROM tenant_domains WHERE domain='"'"'securite.client.test'"'"'")" = f ]'
check "vérification sans enregistrement TXT refusée" 'c "$ADMIN" "$BASE/admin/domains/verify" -d domain=securite.client.test -d back=tenants | grep -q "introuvable"'
sql "UPDATE tenant_domains SET verified = TRUE WHERE domain='securite.client.test'" >/dev/null   # simule le TXT publié
CH="securite.client.test"
check "inscription anonyme impossible sur l'espace client" '[ "$(curl -s -o /dev/null -w "%{http_code}" -H "Host: $CH" -H "Origin: http://$CH" "$BASE/register" -d name=Intrus -d email=intrus@pirate.example -d password=une-phrase-de-passe-solide)" = 403 ]'
check "page d'inscription fermée sur l'espace client" '[[ "$(curl -s -o /dev/null -w "%{redirect_url}" -H "Host: $CH" "$BASE/register")" == */login ]]'
check "aucun intrus créé" '[ "$(sql "SELECT count(*) FROM users WHERE email='"'"'intrus@pirate.example'"'"'")" = 0 ]'

echo "V4 · Domaines"
CLIENT="$TMP/client"
curl -s -o /dev/null -b "$CLIENT" -c "$CLIENT" -H "Host: $CH" -H "Origin: http://$CH" "$BASE/login" -d email=claire@client.test -d "password=$CPW"
curl -s -o /dev/null -b "$CLIENT" -c "$CLIENT" -H "Host: $CH" "$BASE/account/mfa"
CS=$(sql "SELECT totp_secret FROM users WHERE email='claire@client.test'")
next_step
curl -s -o /dev/null -b "$CLIENT" -c "$CLIENT" -H "Host: $CH" -H "Origin: http://$CH" "$BASE/account/mfa" -d "code=$(totp "$CS")"
curl -s -o /dev/null -b "$CLIENT" -c "$CLIENT" -H "Host: $CH" -H "Origin: http://$CH" "$BASE/admin/domains" -d domain=vigie.instance.example
check "un domaine ajouté reste non vérifié" '[ "$(sql "SELECT verified FROM tenant_domains WHERE domain='"'"'vigie.instance.example'"'"'")" = f ]'
check "un domaine non vérifié ne mène pas à l'espace qui l'a déclaré" '! curl -s -H "Host: vigie.instance.example" "$BASE/login" | grep -q "<span>Client</span>"'
check "un espace client ne peut pas vérifier le domaine d'un autre" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$CLIENT" -H "Host: $CH" -H "Origin: http://$CH" "$BASE/admin/domains/verify" -d domain=localhost)" = 404 ]'

echo "V2 · Force brute sur le mot de passe"
for i in $(seq 10); do curl -s -o /dev/null -H "Origin: $BASE" "$BASE/login" -d email=legit@exemple.fr -d "password=essai-$i"; done
check "11e essai bloqué (429)" '[ "$(curl -s -o /dev/null -w "%{http_code}" -H "Origin: $BASE" "$BASE/login" -d email=legit@exemple.fr -d password=essai-11)" = 429 ]'
check "le blocage vise le compte, pas les autres" '[ "$(curl -s -o /dev/null -w "%{http_code}" -H "Origin: $BASE" "$BASE/login" -d email=admin@exemple.fr -d password=mauvais)" = 200 ]'

echo "V7, V9 · Rejeu TOTP et rotation de session"
S1="$TMP/s1"; S2="$TMP/s2"
c "$S1" "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide -o /dev/null
BEFORE=$(awk '/vigie_session/ {print $7}' "$S1")
next_step
CODE=$(totp "$SECRET")
check "code accepté une première fois" '[ "$(code "$S1" -X POST "$BASE/login/mfa" -d code=$CODE)" = 303 ]'
AFTER=$(awk '/vigie_session/ {print $7}' "$S1")
check "jeton de session renouvelé après la MFA" '[ -n "$AFTER" ] && [ "$BEFORE" != "$AFTER" ]'
check "l'ancien jeton ne donne plus accès" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "vigie_session=$BEFORE" "$BASE/")" = 303 ]'
c "$S2" "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide -o /dev/null
check "même code refusé au rejeu" 'c "$S2" "$BASE/login/mfa" -d code=$CODE | grep -q "déjà utilisé"'

echo "Contrôles d'autorisation et d'entrée (déjà conformes)"
c "$ADMIN" "$BASE/admin/users" --data-urlencode 'name=<script>alert(1)</script>' -d email=xss@exemple.fr -d 'department="><img src=x onerror=alert(1)>' -o /dev/null
check "XSS stockée échappée" '! c "$ADMIN" "$BASE/admin/users" | grep -qE "<script>alert|<img src=x"'
check "UUID piégé refusé" '[ "$(code "$ADMIN" "$BASE/training/1%27%20OR%201=1--")" = 400 ]'
OTHER=$(sql "SELECT id FROM tenants WHERE slug='client'")
CID=$(sql "INSERT INTO phishing_campaigns(tenant_id,name,template_id) SELECT '$OTHER','Secret',id FROM phishing_templates LIMIT 1 RETURNING id" | head -1)
check "campagne d'un autre espace : consultation 404" '[ "$(code "$ADMIN" "$BASE/phishing/$CID")" = 404 ]'
check "campagne d'un autre espace : lancement 404" '[ "$(code "$ADMIN" -X POST "$BASE/phishing/$CID/launch")" = 404 ]'
check "traversée de chemin sur /static" '[ "$(curl -s -o /dev/null -w "%{http_code}" --path-as-is "$BASE/static/../Cargo.toml")" = 404 ]'
head -c 3000000 /dev/zero | tr '\0' a > "$TMP/big"
check "corps de plus de 2 Mo refusé" '[ "$(curl -s -o /dev/null -w "%{http_code}" -H "Origin: $BASE" "$BASE/login" --data-urlencode password@"$TMP/big" -d email=a@b.c)" = 413 ]'
sql "UPDATE users SET department='=HYPERLINK(\"http://x\")' WHERE email='xss@exemple.fr'" >/dev/null
check "formule neutralisée dans l'export CSV" 'c "$ADMIN" "$BASE/dashboard/export.csv" | grep -q "\"'"'"'=HYPERLINK"'
LPW=apprenant-phrase-de-passe
activate "$(c "$ADMIN" "$BASE/admin/users" -d email=apprenant@exemple.fr -d name=Apprenant)" "$LPW" >/dev/null
L="$TMP/learner"; c "$L" "$BASE/login" -d email=apprenant@exemple.fr -d "password=$LPW" -o /dev/null
for u in /admin/users /admin/branding /phishing /dashboard /dashboard/export.csv /admin/tenants; do
  check "collaborateur sur $u : 403" '[ "$(code "$L" "$BASE$u")" = 403 ]'
done
LID=$(sql "SELECT id FROM users WHERE email='apprenant@exemple.fr'")
c "$ADMIN" -X POST "$BASE/admin/users/$LID/deactivate" -o /dev/null
check "session coupée à la désactivation" '[ "$(code "$L" "$BASE/")" = 303 ]'

echo "Invitations et réinitialisation du mot de passe"
check "lien d'invitation à usage unique" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE$CLINK")" = 404 ]'
check "lien forgé refusé" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/invitation/$(printf "b%.0s" $(seq 64))")" = 404 ]'
check "jeton malformé refusé" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/password/reset/abc")" = 404 ]'
check "aucun jeton stocké en clair" '[ "$(sql "SELECT count(*) FROM account_tokens WHERE token_hash = '"'"'${CLINK##*/}'"'"'")" = 0 ]'
check "aucun mot de passe temporaire affiché" '! c "$ADMIN" "$BASE/admin/users" -d email=sans-mdp@exemple.fr -d name=SansMdp | grep -qi "mot de passe temporaire"'
check "compte invité : connexion impossible avant activation" 'curl -s -H "Origin: $BASE" "$BASE/login" -d email=sans-mdp@exemple.fr -d password=quelconque-mot-de-passe | grep -q "Identifiants incorrects"'
KNOWN=$(curl -s -H "Origin: $BASE" "$BASE/password/forgot" -d email=admin@exemple.fr | sed 's/admin@exemple.fr//g')
UNKNOWN=$(curl -s -H "Origin: $BASE" "$BASE/password/forgot" -d email=personne@exemple.fr | sed 's/personne@exemple.fr//g')
check "mot de passe oublié : même réponse, compte connu ou non" '[ "$KNOWN" = "$UNKNOWN" ] && grep -q "Si un compte correspond" <<<"$KNOWN"'
for i in 1 2 3; do curl -s -o /dev/null -H "Origin: $BASE" "$BASE/password/forgot" -d email=apprenant2@exemple.fr; done
c "$ADMIN" "$BASE/admin/users" -d email=apprenant2@exemple.fr -d name=Apprenant2 -o /dev/null
sql "DELETE FROM account_tokens WHERE purpose='reset'" >/dev/null
curl -s -o /dev/null -H "Origin: $BASE" "$BASE/password/forgot" -d email=apprenant2@exemple.fr
check "mot de passe oublié : 3 demandes par compte et par quart d'heure" '[ "$(sql "SELECT count(*) FROM account_tokens WHERE purpose='"'"'reset'"'"'")" = 0 ]'
check "les jetons expirent (invitation 7 jours, réinitialisation 1 heure)" '[ "$(sql "SELECT bool_and(expires_at <= created_at + interval '"'"'7 days 1 minute'"'"') FROM account_tokens")" = t ]'

echo "V3 · Force brute sur le code MFA"
M="$TMP/mfa"
c "$M" "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide -o /dev/null
CODES=""
for i in 1 2 3 4 5 6; do CODES="$CODES $(code "$M" -X POST "$BASE/login/mfa" -d code=00000$i)"; done
check "verrouillage après 5 échecs au plus (429)" '[[ "$CODES" == *429* ]]'
check "aucun code accepté pendant l'attaque" '[[ "$CODES" != *" 303"*429* ]]'
check "la session en attente n'existe plus" '[ "$(code "$M" "$BASE/login/mfa")" = 303 ]'
check "échecs MFA journalisés" '[ "$(sql "SELECT count(*) FROM audit_log WHERE action='"'"'auth.mfa_locked'"'"'")" -ge 1 ]'

echo "Audit de décembre 2026 (2) · Fonctionnalités récentes"
CLAIRE=$(sql "SELECT id FROM users WHERE email='claire@client.test'")
check "S1 export des données d'un compte d'un autre espace : 404" '[ "$(code "$ADMIN" "$BASE/admin/users/$CLAIRE/export.json")" = 404 ]'
check "S1 effacement d'un compte d'un autre espace : 404" '[ "$(code "$ADMIN" "$BASE/admin/users/$CLAIRE/erase" -d confirm=on)" = 404 ] && [ "$(sql "SELECT count(*) FROM users WHERE id='"'"'$CLAIRE'"'"'")" = 1 ]'
check "S1 réinitialisation MFA d'un compte d'un autre espace : 404" '[ "$(code "$ADMIN" -X POST "$BASE/admin/users/$CLAIRE/mfa-reset")" = 404 ]'
CTID=$(sql "SELECT id FROM tenants WHERE slug='client'")
RID=$(sql "INSERT INTO suspicious_reports (tenant_id, source, subject) VALUES ('$CTID', 'outlook', 'x') RETURNING id" | head -1)
c "$ADMIN" -X POST "$BASE/phishing/reports/$RID/handled" -o /dev/null
check "S1 signalement d'un autre espace non modifiable" '[ -z "$(sql "SELECT handled_at FROM suspicious_reports WHERE id=$RID")" ]'
CODES=""; for i in $(seq 1 61); do CODES="$CODES $(curl -s -o /dev/null -w '%{http_code}' -H 'Content-Type: application/json' -d '{}' "$BASE/addin/report/cle-$i")"; done
check "S2 force brute sur la clé du bouton « Signaler » : 429" '[[ "$CODES" == *429* ]] && [[ "$CODES" != *200* ]]'
check "S3 relais SMTP vers l'adresse de métadonnées du cloud refusé" 'c "$ADMIN" "$BASE/admin/mail" -d from_address=a@b.fr --data-urlencode "smtp_url=smtps://169.254.169.254:465" | grep -q "adresse privée : refusé"'
check "S3 relais SMTP vers une boucle locale refusé" 'c "$ADMIN" "$BASE/admin/mail" -d from_address=a@b.fr --data-urlencode "smtp_url=smtp://localhost:25" | grep -q "adresse privée : refusé"'
check "S4 signature de satellite forgée refusée par SCIM et l'API" '[ "$(curl -s -o /dev/null -w "%{http_code}" -H "Authorization: Extension sms:$(date +%s):abcdefghijklmnopqrst:$(printf 0%.0s $(seq 64))" "$BASE/scim/v2/Users")" = 401 ] && [ "$(curl -s -o /dev/null -w "%{http_code}" -H "Authorization: Extension sms:$(date +%s):abcdefghijklmnopqrst:$(printf 0%.0s $(seq 64))" "$BASE/api/v1/users")" = 401 ]'
check "S4 passerelle sans satellite déclaré : 404" '[ "$(code "$ADMIN" "$BASE/m/sms/")" = 404 ]'
c "$ADMIN" "$BASE/admin/users" -d email=apprenant2@exemple.fr -d name=Apprenant2 -o /dev/null
sql "UPDATE users SET password_hash = (SELECT password_hash FROM users WHERE email='apprenant@exemple.fr') WHERE email='apprenant2@exemple.fr'" >/dev/null
L2="$TMP/learner2"; c "$L2" "$BASE/login" -d email=apprenant2@exemple.fr -d "password=$LPW" -o /dev/null
check "S5 passkey : ajout refusé sans double authentification par code" '[ "$(code "$L2" -X POST "$BASE/account/passkeys/options")" = 400 ]'
check "S5 passkey : connexion sans session en attente refusée" '[ "$(curl -s -o /dev/null -w "%{http_code}" -H "Origin: $BASE" -H "Content-Type: application/json" -d "{}" "$BASE/login/mfa/passkey/options")" != 200 ]'
check "S6 réglages RGPD réservés aux administrateurs" '[ "$(code "$L2" "$BASE/admin/privacy")" = 403 ]'
CL="$TMP/claire"; curl -s -o /dev/null -b "$CL" -c "$CL" -H "Host: $CH" -H "Origin: http://$CH" "$BASE/login" -d email=claire@client.test -d "password=$CPW"
CODE_SEATS=$(curl -s -o /dev/null -w '%{http_code}' -b "$CL" -H "Host: $CH" -H "Origin: http://$CH" "$BASE/admin/tenants/client/seats" -d seats=999)
check "S7 un client ne fixe pas ses propres sièges" '[[ "$CODE_SEATS" =~ ^(303|403)$ ]] && [ -z "$(sql "SELECT seat_limit FROM tenants WHERE slug='"'"'client'"'"'")" ]'
check "S8 métriques absentes du port de l'application" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/metrics")" = 404 ]'
check "S9 page du complément Outlook : clé requise, pas d'affichage en cadre ailleurs" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/addin/outlook/0/commands.html")" = 404 ] && curl -sI "$BASE/login" | grep -qi "x-frame-options: DENY"'

echo
if [ "$FAILED" = 0 ]; then echo "Tous les tests de sécurité sont passés."; else echo "Des tests de sécurité ont échoué."; exit 1; fi
