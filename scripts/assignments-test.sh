#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Parcours assignés, formation juste à temps et relances.
#
# Prérequis : instance où le test de fumée a tourné, lancée avec
# JOBS_INTERVAL_SECONDS=1 REMINDER_AFTER_HOURS=0 REMINDER_EVERY_HOURS=0.
# Usage : BASE=… PSQL=… scripts/assignments-test.sh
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
HASH=$(sql "SELECT password_hash FROM users WHERE email='admin@exemple.fr'")
sql "UPDATE users SET password_hash='$HASH', role='learner', is_active=TRUE WHERE email IN ('alice@exemple.fr','bob@exemple.fr','chloe@exemple.fr')" >/dev/null
login() { curl -s -o /dev/null -b "$TMP/$1" -c "$TMP/$1" "$BASE/login" -d "email=$1@exemple.fr" -d password=une-phrase-de-passe-solide; }
login bob; login chloe
COURSE=$(sql "SELECT id FROM courses WHERE tenant_id IS NULL ORDER BY position OFFSET 1 LIMIT 1")
TITLE=$(sql "SELECT title FROM courses WHERE id='$COURSE'")

echo "Affectation par l'administrateur"
out=$(a "$BASE/admin/assignments" -d "course_id=$COURSE" -d department=Finance -d days=10)
check "module assigné au service Finance" 'grep -q "2 personne(s)" <<<"$out" && [ "$(sql "SELECT count(*) FROM course_assignments WHERE course_id='"'"'$COURSE'"'"' AND reason='"'"'manual'"'"'")" = 2 ]'
check "échéance à 10 jours" '[ "$(sql "SELECT bool_and(due_at::date = (now() + interval '"'"'10 days'"'"')::date) FROM course_assignments WHERE course_id='"'"'$COURSE'"'"'")" = t ]'
check "nouvelle affectation : personne en double" 'a "$BASE/admin/assignments" -d "course_id=$COURSE" -d department=Finance -d days=10 | grep -q "Personne à ajouter"'
check "module affiché sur l'accueil du collaborateur" 'curl -s -b "$TMP/bob" "$BASE/" | grep -qF "$TITLE" && curl -s -b "$TMP/bob" "$BASE/" | grep -q "À suivre"'
check "hors périmètre : rien sur l'accueil" '! curl -s -b "$TMP/chloe" "$BASE/" | grep -q "À suivre"'
check "suivi dans l'administration" 'a "$BASE/admin/assignments" | grep -qF "$TITLE"'

echo "Validation"
Q=( $(sql "SELECT id || ':' || correct_index FROM quiz_questions WHERE course_id='$COURSE' ORDER BY position") )
args=(); for q in "${Q[@]}"; do args+=(-d "q_${q%%:*}=${q##*:}"); done
curl -s -o /dev/null -b "$TMP/bob" "$BASE/training/$COURSE/quiz" "${args[@]}"
check "quiz réussi : affectation terminée" '[ -n "$(sql "SELECT completed_at FROM course_assignments a JOIN users u ON u.id=a.user_id WHERE u.email='"'"'bob@exemple.fr'"'"' AND course_id='"'"'$COURSE'"'"'")" ]'
check "module retiré de « À suivre »" '! curl -s -b "$TMP/bob" "$BASE/" | grep -q "À suivre"'

BOB_REMINDERS=$(sql "SELECT reminders_sent FROM course_assignments a JOIN users u ON u.id=a.user_id WHERE u.email='bob@exemple.fr' AND course_id='$COURSE'")

echo "Formation juste à temps"
TPL=$(sql "SELECT id FROM phishing_templates WHERE tenant_id IS NULL AND learning_course_id IS NOT NULL ORDER BY name LIMIT 1")
JIT=$(sql "SELECT learning_course_id FROM phishing_templates WHERE id='$TPL'")
loc=$(a -o /dev/null -w '%{redirect_url}' "$BASE/phishing/new" -d name=JAT -d "template_id=$TPL" -d department=RH)
CID=${loc##*/}
a -o /dev/null -X POST "$BASE/phishing/$CID/launch"
TOKEN=$(sql "SELECT pt.token FROM phishing_targets pt JOIN users u ON u.id=pt.user_id WHERE pt.campaign_id='$CID' AND u.email='chloe@exemple.fr'")
curl -s -o /dev/null "$BASE/t/c/$TOKEN"
check "clic : module associé assigné aussitôt" '[ "$(sql "SELECT reason || '"'"'|'"'"' || (due_at::date = (now() + interval '"'"'7 days'"'"')::date) FROM course_assignments a JOIN users u ON u.id=a.user_id WHERE u.email='"'"'chloe@exemple.fr'"'"' AND course_id='"'"'$JIT'"'"'")" = "simulation|true" ]'
curl -s -o /dev/null "$BASE/t/c/$TOKEN"
check "second clic : pas de doublon" '[ "$(sql "SELECT count(*) FROM course_assignments WHERE course_id='"'"'$JIT'"'"' AND source_id='"'"'$CID'"'"'")" = 1 ]'
check "accueil : mention de la simulation" 'curl -s -b "$TMP/chloe" "$BASE/" | grep -q "proposé après un exercice de simulation"'
check "jeton inconnu : aucune affectation" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/t/c/$(printf "c%.0s" $(seq 64))")" = 404 ]'

echo "Relances"
sleep 4
check "relance envoyée par la tâche de fond" '[ "$(sql "SELECT min(reminders_sent) FROM course_assignments WHERE completed_at IS NULL")" -ge 1 ]'
sleep 4
check "trois relances au plus" '[ "$(sql "SELECT max(reminders_sent) FROM course_assignments")" = 3 ]'
check "aucune relance après la validation" '[ "$(sql "SELECT reminders_sent FROM course_assignments a JOIN users u ON u.id=a.user_id WHERE u.email='"'"'bob@exemple.fr'"'"' AND course_id='"'"'$COURSE'"'"'")" = "$BOB_REMINDERS" ]'

echo "Droits et cloisonnement"
check "collaborateur : page interdite (403)" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$TMP/chloe" "$BASE/admin/assignments")" = 403 ]'
OTHER=$(sql "INSERT INTO tenants (slug, name) VALUES ('autre-parcours', 'Autre') RETURNING id" | head -1)
OC=$(sql "INSERT INTO courses (tenant_id, title, summary, content_html) VALUES ('$OTHER', 'Secret', 's', 'x') RETURNING id" | head -1)
check "module d'un autre espace : refusé (404)" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/admin/assignments" -d "course_id=$OC" -d days=5)" = 404 ]'
sql "DELETE FROM tenants WHERE id='$OTHER'" >/dev/null
check "annulation des affectations en cours" 'a -X POST "$BASE/admin/assignments/$COURSE/cancel" | grep -q "1 affectation(s) en cours annulée(s)"'
check "historique des affectations terminées conservé" '[ "$(sql "SELECT count(*) FROM course_assignments WHERE course_id='"'"'$COURSE'"'"' AND completed_at IS NOT NULL")" = 1 ]'

echo "Rapport de conformité"
code=$(curl -s -b "$A" -o "$TMP/r.pdf" -D "$TMP/h" -w '%{http_code}' "$BASE/dashboard/report.pdf?months=6")
check "rapport PDF généré" '[ "$code" = 200 ] && head -c 5 "$TMP/r.pdf" | grep -q "%PDF-" && grep -qi "content-type: application/pdf" "$TMP/h"'
SHA=$(sha256sum "$TMP/r.pdf" | cut -d" " -f1)
check "empreinte inscrite au journal d'audit" '[ "$(sql "SELECT detail->>'"'"'sha256'"'"' FROM audit_log WHERE action='"'"'report.generated'"'"' ORDER BY id DESC LIMIT 1")" = "$SHA" ]'
check "police embarquée (texte accentué lisible)" 'grep -qa "AtkinsonHyperlegible" "$TMP/r.pdf"'
check "collaborateur : rapport interdit (403)" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$TMP/chloe" "$BASE/dashboard/report.pdf")" = 403 ]'
check "période bornée (36 mois au plus)" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/dashboard/report.pdf?months=999")" = 200 ] && [ "$(sql "SELECT detail->>'"'"'months'"'"' FROM audit_log WHERE action='"'"'report.generated'"'"' ORDER BY id DESC LIMIT 1")" = 36 ]'

[ "$FAILED" = 0 ] && echo && echo "Tous les tests des parcours sont passés." || { echo; echo "Échec de tests des parcours."; exit 1; }
