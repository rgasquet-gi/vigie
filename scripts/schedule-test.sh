#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Campagnes planifiées, étalées et récurrentes.
#
# Prérequis : instance où le test de fumée a tourné, lancée avec
# JOBS_INTERVAL_SECONDS=1 (et DEFAULT_TIMEZONE=Europe/Paris, par défaut).
# Usage : BASE=… PSQL=… scripts/schedule-test.sh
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
a -o /dev/null "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide
LAST_STEP=$(( $(date +%s) / 30 )); next_step
a -o /dev/null "$BASE/login/mfa" -d "code=$(totp "$(sql "SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")")"
TPL=$(sql "SELECT id FROM phishing_templates WHERE tenant_id IS NULL AND difficulty = (SELECT difficulty FROM phishing_templates WHERE tenant_id IS NULL GROUP BY difficulty HAVING count(*) > 1 LIMIT 1) ORDER BY name LIMIT 1")
draft() { a -o /dev/null -w '%{redirect_url}' "$BASE/phishing/new" -d "name=$1" -d "template_id=$TPL" -d department=Finance | sed 's#.*/##'; }
paris() { sql "SELECT to_char((now() + interval '$1') AT TIME ZONE 'Europe/Paris', 'YYYY-MM-DD\"T\"HH24:MI')"; }
status() { sql "SELECT status FROM phishing_campaigns WHERE id='$1'"; }
sent() { sql "SELECT count(*) FROM phishing_targets WHERE campaign_id='$1' AND sent_at IS NOT NULL"; }

echo "Planification"
C1=$(draft "Planifiée")
check "date invalide refusée" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/phishing/$C1/schedule" -d at=demain)" = 400 ]'
check "date passée refusée" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/phishing/$C1/schedule" -d "at=$(paris "-2 days")")" = 400 ]'
a -o /dev/null "$BASE/phishing/$C1/schedule" -d "at=$(paris "1 day")" -d spread_hours=0
check "campagne planifiée, rien d'envoyé" '[ "$(status "$C1")" = scheduled ] && [ "$(sent "$C1")" = 0 ]'
check "fuseau appliqué (heure de Paris)" '[ "$(sql "SELECT abs(extract(epoch FROM scheduled_at - (now() + interval '"'"'1 day'"'"'))) < 120 FROM phishing_campaigns WHERE id='"'"'$C1'"'"'")" = t ]'
check "date affichée sur la campagne" 'a "$BASE/phishing/$C1" | grep -q "Lancement planifié le"'
a -o /dev/null -X POST "$BASE/phishing/$C1/unschedule"
check "planification annulée : retour au brouillon" '[ "$(status "$C1")" = draft ]'
a -o /dev/null "$BASE/phishing/$C1/schedule" -d "at=$(paris "1 minute")" -d spread_hours=0
sql "UPDATE phishing_campaigns SET scheduled_at = now() WHERE id='$C1'" >/dev/null
sleep 3
check "lancée automatiquement à l'heure dite" '[ "$(status "$C1")" = running ] && [ "$(sent "$C1")" -ge 1 ]'
check "lancement automatique journalisé" '[ "$(sql "SELECT count(*) FROM audit_log WHERE action='"'"'phishing.campaign_launched'"'"' AND detail->>'"'"'campaign_id'"'"'='"'"'$C1'"'"' AND detail->>'"'"'scheduled'"'"'='"'"'true'"'"'")" = 1 ]'

echo "Envois étalés"
C2=$(draft "Étalée")
a -o /dev/null "$BASE/phishing/$C2/launch" -d spread_hours=72
check "lancée sans envoi immédiat" '[ "$(status "$C2")" = running ] && [ "$(sent "$C2")" = 0 ]'
check "heures d'envoi réparties dans la fenêtre" '[ "$(sql "SELECT bool_and(send_after > now() - interval '"'"'1 minute'"'"' AND send_after <= now() + interval '"'"'72 hours'"'"') FROM phishing_targets WHERE campaign_id='"'"'$C2'"'"'")" = t ]'
FIRST=$(sql "SELECT id FROM phishing_targets WHERE campaign_id='$C2' ORDER BY id LIMIT 1")
sql "UPDATE phishing_targets SET send_after = now() - interval '1 second' WHERE id='$FIRST'" >/dev/null
sleep 3
check "message dû envoyé par la tâche de fond, les autres attendent" '[ "$(sent "$C2")" = 1 ] && [ -n "$(sql "SELECT sent_at FROM phishing_targets WHERE id='"'"'$FIRST'"'"'")" ]'
check "étalement hors bornes refusé" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/phishing/$(draft Bornes)/launch" -d spread_hours=500)" = 400 ]'

echo "Récurrence"
C3=$(draft "Trimestrielle")
a -o /dev/null "$BASE/phishing/$C3/schedule" -d "at=$(paris "1 minute")" -d spread_hours=0 -d recurrence_months=3 -d rotate_templates=on
sql "UPDATE phishing_campaigns SET scheduled_at = now() WHERE id='$C3'" >/dev/null
sleep 3
NEXT=$(sql "SELECT id FROM phishing_campaigns WHERE name LIKE 'Trimestrielle (%' AND status='scheduled'")
check "occurrence suivante planifiée trois mois plus tard" '[ -n "$NEXT" ] && [ "$(sql "SELECT abs(extract(epoch FROM n.scheduled_at - (c.scheduled_at + interval '"'"'3 months'"'"'))) < 5 FROM phishing_campaigns n, phishing_campaigns c WHERE n.id='"'"'$NEXT'"'"' AND c.id='"'"'$C3'"'"'")" = t ]'
check "autre modèle de même difficulté" '[ "$(sql "SELECT n.template_id <> c.template_id AND tn.difficulty = tc.difficulty FROM phishing_campaigns n JOIN phishing_templates tn ON tn.id=n.template_id, phishing_campaigns c JOIN phishing_templates tc ON tc.id=c.template_id WHERE n.id='"'"'$NEXT'"'"' AND c.id='"'"'$C3'"'"'")" = t ]'
check "cibles calculées au lancement de l'occurrence" '[ "$(sql "SELECT count(*) FROM phishing_targets WHERE campaign_id='"'"'$NEXT'"'"'")" = 0 ]'
sql "UPDATE phishing_campaigns SET scheduled_at = now() WHERE id='$NEXT'" >/dev/null
sleep 3
check "occurrence lancée avec le service visé" '[ "$(status "$NEXT")" = running ] && [ "$(sql "SELECT count(*) FROM phishing_targets t JOIN users u ON u.id=t.user_id WHERE t.campaign_id='"'"'$NEXT'"'"' AND u.department <> '"'"'Finance'"'"'")" = 0 ] && [ "$(sent "$NEXT")" -ge 1 ]'
check "la série continue" '[ "$(sql "SELECT count(*) FROM phishing_campaigns WHERE name LIKE '"'"'Trimestrielle (%'"'"' AND status='"'"'scheduled'"'"'")" = 1 ]'

echo "Droits"
check "campagne d'un autre espace : planification impossible" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/phishing/00000000-0000-4000-8000-000000000000/schedule" -d "at=$(paris "1 day")")" = 400 ]'
check "campagne lancée : plus de planification" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/phishing/$C2/schedule" -d "at=$(paris "1 day")")" = 400 ]'

[ "$FAILED" = 0 ] && echo && echo "Tous les tests de planification sont passés." || { echo; echo "Échec de tests de planification."; exit 1; }
