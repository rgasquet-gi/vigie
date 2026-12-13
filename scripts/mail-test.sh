#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Envoi réel des e-mails par SMTP : invitation, réinitialisation du mot de passe
# et simulation de phishing, reçus par le relais de test scripts/smtp-sink.py.
#
# Prérequis : une instance où le test de fumée a déjà tourné (compte
# admin@exemple.fr avec MFA), relancée avec
#   MAIL_MODE=smtp SMTP_URL='smtp://127.0.0.1:1025?tls=none' MAIL_FROM=securite@exemple.fr
# et le relais : python3 scripts/smtp-sink.py "$MAILDIR" 1025
# Usage : BASE=… PSQL=… MAILDIR=… scripts/mail-test.sh
set -u

BASE="${BASE:-http://localhost:8080}"
PSQL="${PSQL:-psql postgres://vigie:vigie@localhost:5432/vigie}"
MAILDIR="${MAILDIR:?MAILDIR doit désigner le dossier du relais de test}"
JAR="$(mktemp)"
trap 'rm -f "$JAR"' EXIT
FAILED=0
pass() { printf '  \033[32m✓\033[0m %s\n' "$1"; }
fail() { printf '  \033[31m✗\033[0m %s\n' "$1"; FAILED=1; }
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
# Dernier message reçu pour une adresse : « champ » = subject, from, text, html ou link.
mail() {
  python3 - "$MAILDIR" "$1" "$2" <<'PY'
import email, email.policy, pathlib, re, sys, time
folder, to, field = sys.argv[1:]
for _ in range(50):
    msgs = [email.message_from_bytes(p.read_bytes(), policy=email.policy.default)
            for p in sorted(pathlib.Path(folder).glob("*.eml"))]
    msgs = [m for m in msgs if to in str(m["To"])]
    if msgs:
        break
    time.sleep(0.2)
else:
    sys.exit(1)
m = msgs[-1]
text = m.get_body(("plain",))
html = m.get_body(("html",))
if field == "subject": print(m["Subject"])
elif field == "from": print(m["From"])
elif field == "text": print(text.get_content() if text else "")
elif field == "html": print(html.get_content() if html else "")
elif field == "link":
    found = re.search(r"https?://[^\s\"<>\]]+/(invitation|password/reset)/[0-9a-f]{64}", html.get_content())
    print(found.group(0) if found else "")
PY
}

echo "Connexion de l'administrateur"
curl -s -o /dev/null -b "$JAR" -c "$JAR" "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide
# Le test précédent a pu consommer le code du pas en cours : on attend le suivant.
LAST_STEP=$(( $(date +%s) / 30 ))
next_step
curl -s -o /dev/null -b "$JAR" -c "$JAR" "$BASE/login/mfa" -d "code=$(totp "$(sql "SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")")"

echo "Invitation"
out=$(curl -s -b "$JAR" -c "$JAR" "$BASE/admin/users" -d email=dora@exemple.fr -d name="Dora Leroy" -d department=Achats)
grep -q "Invitation envoyée à dora@exemple.fr" <<<"$out" && pass "invitation annoncée" || fail "message d'invitation"
grep -q '/invitation/' <<<"$out" && fail "lien affiché alors que l'e-mail est parti" || pass "aucun lien affiché à l'administrateur"
[[ "$(mail dora@exemple.fr subject)" == "Votre accès à "* ]] && pass "e-mail d'invitation reçu" || fail "e-mail d'invitation"
[[ "$(mail dora@exemple.fr from)" == *"<securite@exemple.fr>" ]] && pass "expéditeur MAIL_FROM, nom de l'espace" || fail "expéditeur ($(mail dora@exemple.fr from))"
mail dora@exemple.fr text | grep -q "Bonjour Dora Leroy" && pass "version texte présente" || fail "version texte"
LINK=$(mail dora@exemple.fr link)
r=$(curl -s "${LINK/#*\/invitation/$BASE/invitation}" -d password=dora-phrase-solide -d confirm=dora-phrase-solide)
grep -q "Compte activé" <<<"$r" && pass "compte activé depuis l'e-mail" || fail "activation"

echo "Renvoi d'invitation"
curl -s -o /dev/null -b "$JAR" -c "$JAR" "$BASE/admin/users" -d email=eve@exemple.fr -d name=Eve
FIRST=$(mail eve@exemple.fr link)
EID=$(sql "SELECT id FROM users WHERE email='eve@exemple.fr'")
curl -s -b "$JAR" -c "$JAR" -X POST "$BASE/admin/users/$EID/invite" | grep -q "Invitation renvoyée" && pass "invitation renvoyée" || fail "renvoi"
SECOND=$(mail eve@exemple.fr link)
[ "$FIRST" != "$SECOND" ] && [ "$(curl -s -o /dev/null -w '%{http_code}' "${FIRST/#*\/invitation/$BASE/invitation}")" = 404 ] && pass "l'ancien lien est révoqué" || fail "révocation"

echo "Mot de passe oublié"
curl -s -o /dev/null "$BASE/password/forgot" -d email=dora@exemple.fr
[[ "$(mail dora@exemple.fr subject)" == "Réinitialiser"* ]] && pass "e-mail de réinitialisation reçu" || fail "e-mail de réinitialisation"
RLINK=$(mail dora@exemple.fr link)
r=$(curl -s "${RLINK/#*\/password\/reset/$BASE/password/reset}" -d password=dora-nouvelle-phrase -d confirm=dora-nouvelle-phrase)
grep -q "Mot de passe changé" <<<"$r" && pass "mot de passe changé" || fail "réinitialisation"
r=$(curl -s "$BASE/login" -d email=dora@exemple.fr -d password=dora-phrase-solide); grep -q "Identifiants incorrects" <<<"$r" && pass "l'ancien mot de passe ne marche plus" || fail "ancien mot de passe"
[[ "$(curl -s -o /dev/null -w '%{redirect_url}' "$BASE/login" -d email=dora@exemple.fr -d password=dora-nouvelle-phrase)" == */ ]] && pass "connexion avec le nouveau" || fail "nouveau mot de passe"
n=$(ls "$MAILDIR" | wc -l); curl -s -o /dev/null "$BASE/password/forgot" -d email=inconnu@exemple.fr; sleep 1
[ "$(ls "$MAILDIR" | wc -l)" = "$n" ] && pass "aucun e-mail pour une adresse inconnue" || fail "e-mail vers une adresse inconnue"

echo "Simulation de phishing"
TPL=$(sql "SELECT id FROM phishing_templates WHERE tenant_id IS NULL ORDER BY name LIMIT 1")
loc=$(curl -s -b "$JAR" -c "$JAR" -o /dev/null -w '%{redirect_url}' "$BASE/phishing/new" -d name=Smtp -d "template_id=$TPL" -d department=Achats)
CID=${loc##*/}
curl -s -o /dev/null -b "$JAR" -c "$JAR" -X POST "$BASE/phishing/$CID/launch"
[ "$(sql "SELECT count(*) FROM phishing_targets WHERE campaign_id='$CID' AND sent_at IS NOT NULL")" -ge 1 ] && pass "simulation envoyée" || fail "lancement"
mail dora@exemple.fr html | grep -q "/t/c/" && pass "e-mail de simulation reçu avec son lien de suivi" || fail "e-mail de simulation"

[ "$FAILED" = 0 ] && echo && echo "Tous les tests d'envoi sont passés." || { echo; echo "Échec de tests d'envoi."; exit 1; }
