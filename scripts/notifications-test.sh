#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Satellite « Notifications Teams et Slack » branché sur Vigie.
#
# Prérequis : instance où le test de fumée a tourné, lancée avec
#   JOBS_INTERVAL_SECONDS=1
#   EXTENSIONS='[{"slug":"notifications","name":"Notifications","url":"http://127.0.0.1:9500","menu":"Notifications","roles":["admin"]}]'
#   EXTENSION_SECRET_NOTIFICATIONS=…
# le satellite (NOTIFY_ALLOWED_HOSTS=127.0.0.1 NOTIFY_ALLOW_HTTP=true PORT=9500 …)
# et le récepteur : python3 scripts/webhook-sink.py "$SINK" 9151 5515
# Usage : BASE=… PSQL=… SINK=… scripts/notifications-test.sh
set -u

BASE="${BASE:-http://localhost:8080}"
PSQL="${PSQL:-psql postgres://vigie:vigie@localhost:5432/vigie}"
SINK="${SINK:?SINK doit désigner le dossier du récepteur}"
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
count() { ls "$SINK"/http-*.json 2>/dev/null | wc -l; }
last() { ls "$SINK"/http-*.json | sort | tail -1; }
wait_more() { for _ in $(seq 1 30); do [ "$(count)" -gt "$1" ] && return 0; sleep 0.5; done; return 1; }
body() { python3 -c "import json,sys; print(json.load(open(sys.argv[1]))['body'])" "$(last)"; }

echo "Réglages"
check "page des notifications dans l'espace" 'a "$BASE/m/notifications/" | grep -q "Notifications Teams, Slack et Google Chat"'
check "adresse hors Slack, Microsoft et Google refusée" 'a "$BASE/m/notifications/" -d kind=slack --data-urlencode "url=https://ailleurs.example/hook" | grep -q "Seuls les webhooks Slack"'
a -o /dev/null "$BASE/m/notifications/" -d kind=slack --data-urlencode "url=http://127.0.0.1:9151/ok" -d events=report.suspicious -d events=campaign.launched
check "canal enregistré, adresse masquée" 'p=$(a "$BASE/m/notifications/"); grep -q "Notifications actives vers <strong>Slack</strong>" <<<"$p" && ! grep -q "9151" <<<"$p"'
n=$(count); a -o /dev/null -X POST "$BASE/m/notifications/test"
check "message de test reçu (Slack)" 'wait_more $n && body | grep -q "\"text\": \"Test"'

echo "Événements"
TPL=$(sql "SELECT id FROM phishing_templates WHERE tenant_id IS NULL ORDER BY name LIMIT 1")
a -o /dev/null "$BASE/phishing/new" -d name=Notifiee -d "template_id=$TPL" -d department=Finance
CID=$(sql "SELECT id FROM phishing_campaigns WHERE name='Notifiee'")
n=$(count); a -o /dev/null -X POST "$BASE/phishing/$CID/launch"
check "campagne lancée publiée dans le canal" 'wait_more $n && body | grep -q "Campagne de simulation lancée"'
a -o /dev/null "$BASE/phishing/reports"
KEY=$(sql "SELECT report_key FROM tenants t JOIN users u ON u.tenant_id = t.id WHERE u.email='admin@exemple.fr'")
n=$(count)
curl -s -o /dev/null -H 'Content-Type: application/json' -d '{"source":"outlook","subject":"Facture","from":"x@pirate.example","reporter":"alice@exemple.fr"}' "$BASE/addin/report/$KEY"
check "message suspect publié, avec lien vers les signalements" 'wait_more $n && body | grep -q "Message suspect signalé par alice@exemple.fr" && body | grep -q "/phishing/reports"'
TOKEN=$(sql "SELECT token FROM phishing_targets WHERE campaign_id='$CID' LIMIT 1")
n=$(count); curl -s -o /dev/null "$BASE/t/c/$TOKEN"; sleep 3
check "événement non choisi (clic) : rien publié" '[ "$(count)" = "$n" ]'
a -o /dev/null "$BASE/m/notifications/" -d kind=teams -d events=simulation.clicked
n=$(count)
TOKEN2=$(sql "SELECT token FROM phishing_targets WHERE campaign_id='$CID' AND token <> '$TOKEN' LIMIT 1")
curl -s -o /dev/null "$BASE/t/c/$TOKEN2"
check "Teams : carte adaptative, clic jamais nominatif" 'wait_more $n && body | grep -q "AdaptiveCard" && body | grep -q "Un collaborateur a cliqué" && ! body | grep -qi "bob\|alice"'

echo "Micro-quiz"
HASH=$(sql "SELECT password_hash FROM users WHERE email='admin@exemple.fr'")
sql "UPDATE users SET password_hash='$HASH', role='learner', is_active=TRUE, totp_enabled=FALSE WHERE email='bob@exemple.fr'" >/dev/null
B="$TMP/b"; curl -s -o /dev/null -b "$B" -c "$B" "$BASE/login" -d email=bob@exemple.fr -d password=une-phrase-de-passe-solide
check "réglage du micro-quiz" 'a "$BASE/m/notifications/quiz-settings" -d day=2 -d hour=9 | grep -q "Micro-quiz chaque mercredi à 9 h."'
n=$(count); a -o /dev/null -X POST "$BASE/m/notifications/quiz-now"
check "question publiée dans le canal (Teams : un bouton par choix)" 'wait_more $n && body | grep -q "Micro-quiz de la semaine" && [ "$(body | grep -o "Action.OpenUrl" | wc -l)" = 4 ]'
LINK=$(body | python3 -c "import json,sys; print(json.loads(sys.stdin.read())['attachments'][0]['content']['actions'][1]['url'])")
QPATH="/${LINK#*://*/}"
check "lien vers Vigie, choix présélectionné" '[[ "$QPATH" == /m/notifications/quiz/*"?c=1" ]]'
page=$(curl -s -b "$B" "$BASE$QPATH")
check "page de réponse pour un collaborateur, sans enregistrer au simple clic" 'grep -q "Valider ma réponse" <<<"$page" && grep -q "value=\"1\" required checked" <<<"$page" && curl -s -b "$B" "$BASE$QPATH" | grep -q "Valider ma réponse"'
check "pas d'entrée de menu pour un collaborateur" '! curl -s -b "$B" "$BASE/" | grep -q "href=\"/m/notifications/\""'
check "entrée de menu pour l'administrateur" 'a "$BASE/" | grep -q "href=\"/m/notifications/\""'
QURL="$BASE${QPATH%%\?*}"
check "réponse enregistrée, correction et statistiques" 'curl -s -b "$B" "$QURL" -d c=1 | grep -q "1 personne(s) ont répondu"'
check "une seule réponse par personne" 'curl -s -b "$B" "$QURL" -d c=0 | grep -q "1 personne(s) ont répondu"'
check "choix invalide refusé" '[ "$(code -b "$A" "$QURL" -d c=9)" = 400 ]'
check "suivi anonyme pour l'administrateur" 'p=$(a "$BASE/m/notifications/"); grep -q "Dernières questions" <<<"$p" && ! grep -q "bob" <<<"$p"'
check "Google Chat : seuls les webhooks d'un espace" 'a "$BASE/m/notifications/" -d kind=gchat --data-urlencode "url=https://chat.googleapis.com/v1/autre" | grep -q "Seuls les webhooks"'
a -o /dev/null "$BASE/m/notifications/" -d kind=gchat -d events=simulation.clicked
n=$(count); a -o /dev/null -X POST "$BASE/m/notifications/quiz-now"
check "Google Chat : carte avec un bouton par choix" 'wait_more $n && body | python3 -c "import json,sys; d=json.load(sys.stdin); b=d[\"cardsV2\"][0][\"card\"][\"sections\"][0][\"widgets\"][1][\"buttonList\"][\"buttons\"]; sys.exit(0 if len(b)==4 and \"/m/notifications/quiz/\" in b[0][\"onClick\"][\"openLink\"][\"url\"] else 1)"'
a -o /dev/null "$BASE/m/notifications/" -d kind=teams -d events=simulation.clicked
check "question inconnue" '[ "$(code -b "$B" "$BASE/m/notifications/quiz/inconnue")" = 404 ]'
check "accès réservé aux personnes connectées" '[ "$(code "$QURL")" = 303 ]'

echo "Panne et droits"
a -o /dev/null "$BASE/m/notifications/" -d kind=slack --data-urlencode "url=http://127.0.0.1:9151/redirect" -d events=report.suspicious
n=$(count); r=$(a "$BASE/m/notifications/test" -X POST)
sleep 1
check "redirection du webhook jamais suivie (pas de rebond vers le réseau interne)" '[ "$(count)" -gt "$n" ] && [ ! -e "$SINK/followed-get.txt" ] && grep -q "chec" <<<"$r"'
a -o /dev/null "$BASE/m/notifications/" -d kind=slack --data-urlencode "url=http://127.0.0.1:9151/fail" -d events=report.suspicious
curl -s -o /dev/null -H 'Content-Type: application/json' -d '{"source":"gmail","subject":"Autre"}' "$BASE/addin/report/$KEY"
sleep 3
check "canal injoignable : Vigie retentera la livraison" '[ "$(sql "SELECT count(*) FROM webhook_deliveries WHERE extension='"'"'notifications'"'"' AND delivered_at IS NULL AND attempts >= 1")" -ge 1 ]'
check "réservé aux administrateurs" '[ "$(code -b "$B" "$BASE/m/notifications/")" = 403 ]'
a -o /dev/null -X POST "$BASE/m/notifications/delete"

exit $FAILED
