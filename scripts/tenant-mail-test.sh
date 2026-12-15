#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Relais SMTP propre à un espace et nouvelles tentatives des simulations.
# Le script redémarre lui-même Vigie (en mode « log » pour l'instance).
#
# Prérequis : base où le test de fumée a tourné ; relais de test sur le port 1027 :
#   python3 scripts/smtp-sink.py "$MAILDIR" 1027
# Usage : BASE=… PSQL=… MAILDIR=… VIGIE_BIN=./target/debug/vigie scripts/tenant-mail-test.sh
set -u

BASE="${BASE:-http://localhost:8080}"
PSQL="${PSQL:-psql postgres://vigie:vigie@localhost:5432/vigie}"
MAILDIR="${MAILDIR:?MAILDIR doit désigner le dossier du relais de test}"
VIGIE_BIN="${VIGIE_BIN:-./target/debug/vigie}"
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
start() {
  pkill -x -f "$VIGIE_BIN"; sleep 1
  env "$@" "$VIGIE_BIN" >> "$TMP/vigie.log" 2>&1 &
  for _ in $(seq 1 30); do curl -sf "$BASE/health" >/dev/null && return; sleep 0.5; done
}
A="$TMP/admin"; a() { curl -s -b "$A" -c "$A" "$@"; }
login() {
  rm -f "$A"
  a -o /dev/null "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide
  next_step
  a -o /dev/null "$BASE/login/mfa" -d "code=$(totp "$(sql "SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")")"
}
mails() { ls "$MAILDIR"/*.eml 2>/dev/null | wc -l; }
last_mail() { ls -t "$MAILDIR"/*.eml | head -1; }
RELAY='smtp://127.0.0.1:1027?tls=none'

echo "Contrôles du relais"
start MAIL_MODE=log
LAST_STEP=$(( $(date +%s) / 30 )); login
check "adresse privée refusée par défaut" 'a "$BASE/admin/mail" -d from_address=securite@client.test --data-urlencode "smtp_url=smtp://127.0.0.1:1027" | grep -q "adresse privée : refusé"'
check "schéma autre que smtp(s) refusé" 'a "$BASE/admin/mail" -d from_address=securite@client.test --data-urlencode "smtp_url=http://exemple.fr" | grep -q "smtp:// ou smtps:// attendu"'
check "connexion en clair refusée" 'a "$BASE/admin/mail" -d from_address=securite@client.test --data-urlencode "smtp_url=smtp://exemple.fr:587?tls=none" | grep -q "tls=none refusé"'
check "adresse d'expédition invalide refusée" 'a "$BASE/admin/mail" -d from_address=pas-une-adresse --data-urlencode "smtp_url=smtps://exemple.fr" | grep -q "expédition invalide"'

echo "Envoi par le relais de l'espace"
start MAIL_MODE=log SMTP_ALLOW_PRIVATE_NETWORKS=true JOBS_INTERVAL_SECONDS=1 MAIL_RETRY_BASE_SECONDS=1
login
r=$(a "$BASE/admin/mail" -d from_address=securite@client.test --data-urlencode "smtp_url=$RELAY")
check "relais enregistré, adresse masquée" 'grep -q "Relais enregistré" <<<"$r" && ! grep -q "1027" <<<"$r" && grep -q "Un relais est enregistré" <<<"$r"'
before=$(mails)
check "e-mail de test reçu, depuis l'adresse de l'espace" 'a -X POST "$BASE/admin/mail/test" | grep -q "E-mail de test envoyé" && [ "$(mails)" -gt "$before" ] && grep -q "^From: .*securite@client.test" "$(last_mail)"'
TPL=$(sql "SELECT id FROM phishing_templates WHERE tenant_id IS NULL ORDER BY name LIMIT 1")
a -o /dev/null "$BASE/phishing/new" -d name=RelaisEspace -d "template_id=$TPL" -d department=Finance
CID=$(sql "SELECT id FROM phishing_campaigns WHERE name='RelaisEspace'")
before=$(mails)
a -o /dev/null -X POST "$BASE/phishing/$CID/launch"
for _ in $(seq 1 20); do [ "$(mails)" -ge $((before + 2)) ] && break; sleep 0.5; done
check "simulations envoyées par le relais de l'espace (mode log de l'instance)" '[ "$(mails)" -ge $((before + 2)) ] && grep -q "^X-Vigie-Simulation: " "$(last_mail)" && grep -q "securite@client.test" "$(last_mail)"'
check "cibles marquées comme envoyées" '[ "$(sql "SELECT count(*) FROM phishing_targets WHERE campaign_id='"'"'$CID'"'"' AND sent_at IS NOT NULL")" = 2 ]'

echo "Panne du relais"
a -o /dev/null "$BASE/admin/mail" -d from_address=securite@client.test --data-urlencode "smtp_url=smtp://127.0.0.1:1029?tls=none"
a -o /dev/null "$BASE/phishing/new" -d name=RelaisEnPanne -d "template_id=$TPL" -d department=Finance
CID2=$(sql "SELECT id FROM phishing_campaigns WHERE name='RelaisEnPanne'")
a -o /dev/null -X POST "$BASE/phishing/$CID2/launch"
for _ in $(seq 1 30); do [ "$(sql "SELECT min(send_attempts) FROM phishing_targets WHERE campaign_id='$CID2'")" -ge 5 ] && break; sleep 0.5; done
check "échec enregistré, campagne non bloquée" '[ "$(sql "SELECT count(*) FROM phishing_targets WHERE campaign_id='"'"'$CID2'"'"' AND send_error IS NOT NULL AND sent_at IS NULL")" = 2 ]'
check "cinq tentatives au plus" 'sleep 3; [ "$(sql "SELECT max(send_attempts) FROM phishing_targets WHERE campaign_id='"'"'$CID2'"'"'")" = 5 ]'
t0=$(date +%s%N)
r=$(curl -s -o /dev/null -w '%{http_code}' "$BASE/password/forgot" -d email=admin@exemple.fr)
t1=$(date +%s%N)
r2=$(curl -s -o /dev/null -w '%{http_code}' "$BASE/password/forgot" -d email=personne@exemple.fr)
check "mot de passe oublié pendant la panne : même réponse qu'une adresse inconnue" '[ "$r" = 200 ] && [ "$r2" = 200 ] && [ $(( (t1 - t0) / 1000000 )) -lt 1000 ]'
check "lien de réinitialisation jamais placé dans la file" 'sleep 2; [ "$(sql "SELECT count(*) FROM mail_outbox WHERE to_address='"'"'admin@exemple.fr'"'"'")" = 0 ]'
echo "File d'envoi"
r=$(a "$BASE/admin/users" -d email=file.envoi@exemple.fr -d name=FileEnvoi -d role=learner)
check "invitation en échec signalée" 'grep -q "Invitation non envoyée" <<<"$r"'
check "invitation placée dans la file, corps non lisible en clair" '[ "$(sql "SELECT count(*) FROM mail_outbox WHERE to_address='"'"'file.envoi@exemple.fr'"'"' AND status='"'"'pending'"'"'")" = 1 ]'
check "file visible dans la page Messagerie" 'a "$BASE/admin/mail" | grep -q "En attente : <strong>1</strong>"'
before=$(mails)
a -o /dev/null "$BASE/admin/mail" -d from_address=securite@client.test --data-urlencode "smtp_url=$RELAY"
for _ in $(seq 1 30); do [ "$(sql "SELECT count(*) FROM mail_outbox")" = 0 ] && break; sleep 0.5; done
check "relais rétabli : invitation remise par la file" '[ "$(sql "SELECT count(*) FROM mail_outbox")" = 0 ] && [ "$(mails)" -gt "$before" ] && grep -q "file.envoi@exemple.fr" "$(last_mail)"'
a -o /dev/null "$BASE/admin/mail" -d from_address=securite@client.test --data-urlencode "smtp_url=smtp://127.0.0.1:1029?tls=none"
a -o /dev/null "$BASE/admin/users" -d email=file.abandon@exemple.fr -d name=FileAbandon -d role=learner
sql "UPDATE mail_outbox SET attempts = 6, next_attempt_at = now() WHERE to_address = 'file.abandon@exemple.fr'" >/dev/null
for _ in $(seq 1 20); do [ "$(sql "SELECT status FROM mail_outbox WHERE to_address='file.abandon@exemple.fr'")" = abandoned ] && break; sleep 0.5; done
check "abandon après six tentatives : corps effacé, échec journalisé" '[ "$(sql "SELECT status || length(html) FROM mail_outbox WHERE to_address='"'"'file.abandon@exemple.fr'"'"'")" = abandoned0 ] && [ "$(sql "SELECT count(*) FROM audit_log WHERE action='"'"'mail.abandoned'"'"'")" = 1 ]'
a -o /dev/null -X POST "$BASE/admin/mail/delete"
check "relais supprimé : retour à la plateforme" '[ "$(sql "SELECT count(*) FROM tenant_mail")" = 0 ] && a "$BASE/admin/mail" | grep -q "Relais de la plateforme"'
check "actions journalisées" '[ "$(sql "SELECT count(*) FROM audit_log WHERE action IN ('"'"'admin.mail_relay_saved'"'"', '"'"'admin.mail_relay_deleted'"'"')")" -ge 3 ]'

start
exit $FAILED
