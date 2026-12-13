#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# API REST, webhooks signés (Vigie et Splunk HEC) et export syslog.
#
# Prérequis : instance où le test de fumée a tourné, lancée avec
# JOBS_INTERVAL_SECONDS=1 WEBHOOK_ALLOW_HTTP=true WEBHOOK_ALLOW_PRIVATE_NETWORKS=true
# SYSLOG_TARGET=udp://127.0.0.1:5514, et les récepteurs :
#   python3 scripts/webhook-sink.py "$SINK" 9100 5514
# Usage : BASE=… PSQL=… SINK=… scripts/integrations-test.sh
set -u

BASE="${BASE:-http://localhost:8080}"
PSQL="${PSQL:-psql postgres://vigie:vigie@localhost:5432/vigie}"
SINK="${SINK:?SINK doit désigner le dossier des récepteurs}"
HOOK="${HOOK:-http://127.0.0.1:9100}"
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
secret_of() { grep -o '<code class="break">[^<]*</code>' <<<"$1" | head -1 | sed 's/<[^>]*>//g'; }
api() { local t=$1; shift; curl -s -o "$TMP/body" -w '%{http_code}' -H "Authorization: Bearer $t" "$@"; }
field() { python3 -c "import json,sys; d=json.load(open('$TMP/body')); print(eval(sys.argv[1]))" "$1"; }

echo "API REST"
check "sans jeton : 401" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/api/v1/me")" = 401 ]'
READ=$(secret_of "$(a "$BASE/admin/integrations/tokens" -d label=Lecture)")
WRITE=$(secret_of "$(a "$BASE/admin/integrations/tokens" -d label=Ecriture -d write=on)")
check "jetons créés et affichés une fois" '[ ${#READ} = 64 ] && [ ${#WRITE} = 64 ] && ! a "$BASE/admin/integrations" | grep -q "$READ"'
check "/me" '[ "$(api "$READ" "$BASE/api/v1/me")" = 200 ] && [ "$(field "d[\"token\"][\"write\"]")" = False ]'
check "/users" '[ "$(api "$READ" "$BASE/api/v1/users?department=Finance")" = 200 ] && [ "$(field "len(d[\"data\"])")" = 2 ]'
check "/courses" '[ "$(api "$READ" "$BASE/api/v1/courses")" = 200 ] && [ "$(field "len(d[\"data\"]) > 0")" = True ]'
check "/stats" '[ "$(api "$READ" "$BASE/api/v1/stats")" = 200 ] && [ "$(field "d[\"data\"][-1][\"department\"]")" = None ]'
check "/campaigns" '[ "$(api "$READ" "$BASE/api/v1/campaigns")" = 200 ]'
COURSE=$(sql "SELECT id FROM courses WHERE tenant_id IS NULL ORDER BY position OFFSET 2 LIMIT 1")
check "écriture refusée avec un jeton de lecture (403)" '[ "$(api "$READ" -X POST -H "Content-Type: application/json" -d "{\"course_id\":\"$COURSE\",\"department\":\"RH\"}" "$BASE/api/v1/assignments")" = 403 ]'
check "affectation par l'API (201)" '[ "$(api "$WRITE" -X POST -H "Content-Type: application/json" -d "{\"course_id\":\"$COURSE\",\"department\":\"RH\",\"days\":5}" "$BASE/api/v1/assignments")" = 201 ] && [ "$(field "len(d[\"assigned\"])")" = 1 ]'
check "corps invalide (400)" '[ "$(api "$WRITE" -X POST -H "Content-Type: application/json" -d "{pas du json" "$BASE/api/v1/assignments")" = 400 ]'
check "événements par curseur" '[ "$(api "$READ" "$BASE/api/v1/events?type=assignment.created")" = 200 ] && [ "$(field "d[\"data\"][-1][\"data\"][\"via\"]")" = api ] && [ "$(api "$READ" "$BASE/api/v1/events?after=$(field "d[\"next_after\"]")")" = 200 ] && [ "$(field "len([e for e in d[\"data\"] if e[\"type\"]==\"assignment.created\"])")" = 0 ]'
OTHER=$(sql "INSERT INTO tenants (slug, name) VALUES ('autre-api', 'Autre') RETURNING id" | head -1)
OT=$(printf "a%.0s" $(seq 64))
sql "INSERT INTO api_tokens (token_hash, tenant_id, label) VALUES (encode(sha256('$OT'::bytea), 'hex'), '$OTHER', 'x')" >/dev/null
check "jeton d'un autre espace : 401" '[ "$(api "$OT" "$BASE/api/v1/users")" = 401 ]'
sql "DELETE FROM tenants WHERE id='$OTHER'" >/dev/null

echo "Webhooks"
r=$(a "$BASE/admin/integrations/webhooks" -d "url=$HOOK/ok" -d format=vigie -d event=course.completed -d event=webhook.test)
SECRET=$(secret_of "$r")
check "webhook enregistré, secret affiché une fois" 'grep -q "Webhook enregistré" <<<"$r" && [ ${#SECRET} = 64 ]'
a -o /dev/null "$BASE/admin/integrations/webhooks" -d "url=$HOOK/hec" -d format=splunk_hec -d hec_token=jeton-hec-123
a -o /dev/null "$BASE/admin/integrations/webhooks" -d "url=$HOOK/fail" -d format=vigie
check "adresse non HTTP(S) refusée" 'a "$BASE/admin/integrations/webhooks" -d "url=ftp://exemple.fr/x" | grep -q "seul HTTPS"'
HASH=$(sql "SELECT password_hash FROM users WHERE email='admin@exemple.fr'")
sql "UPDATE users SET password_hash='$HASH', role='learner', is_active=TRUE WHERE email='chloe@exemple.fr'" >/dev/null
L="$TMP/l"; curl -s -o /dev/null -b "$L" -c "$L" "$BASE/login" -d email=chloe@exemple.fr -d password=une-phrase-de-passe-solide
args=(); for q in $(sql "SELECT id || ':' || correct_index FROM quiz_questions WHERE course_id='$COURSE'"); do args+=(-d "q_${q%%:*}=${q##*:}"); done
curl -s -o /dev/null -b "$L" "$BASE/training/$COURSE/quiz" "${args[@]}"
sleep 4
OK_FILE=$(grep -l '"path": "/ok"' "$SINK"/http-*.json 2>/dev/null | head -1)
check "livraison reçue (course.completed)" '[ -n "$OK_FILE" ] && python3 -c "import json,sys; d=json.load(open(sys.argv[1])); assert d[\"headers\"][\"x-vigie-event\"]==\"course.completed\"; assert json.loads(d[\"body\"])[\"data\"][\"course_id\"]==sys.argv[2]" "$OK_FILE" "$COURSE"'
check "signature HMAC valide" 'python3 - "$OK_FILE" "$SECRET" <<'"'"'PY'"'"'
import hashlib, hmac, json, sys
d = json.load(open(sys.argv[1])); sig = d["headers"]["x-vigie-signature"]
t = sig.split(",")[0][2:]; v1 = sig.split("v1=")[1]
expected = hmac.new(sys.argv[2].encode(), (t + "." + d["body"]).encode(), hashlib.sha256).hexdigest()
sys.exit(0 if hmac.compare_digest(v1, expected) else 1)
PY'
check "format Splunk HEC (jeton, enveloppe)" 'f=$(grep -l "\"path\": \"/hec\"" "$SINK"/http-*.json | head -1); [ -n "$f" ] && python3 -c "import json,sys; d=json.load(open(sys.argv[1])); assert d[\"headers\"][\"authorization\"]==\"Splunk jeton-hec-123\"; b=json.loads(d[\"body\"]); assert b[\"sourcetype\"]==\"vigie:event\" and \"event\" in b" "$f"'
check "échec : nouvelle tentative programmée" '[ "$(sql "SELECT bool_and(d.attempts >= 1 AND d.delivered_at IS NULL AND d.next_attempt_at > now()) FROM webhook_deliveries d JOIN webhooks w ON w.id=d.webhook_id WHERE w.url LIKE '"'"'%/fail'"'"'")" = t ]'
check "erreur affichée dans l'administration" 'a "$BASE/admin/integrations" | grep -q "réponse HTTP 500"'
WID=$(sql "SELECT id FROM webhooks WHERE url LIKE '%/ok'")
before=$(ls "$SINK"/http-*.json | wc -l)
a -o /dev/null -X POST "$BASE/admin/integrations/webhooks/$WID/test"
check "bouton « Tester »" '[ "$(ls "$SINK"/http-*.json | wc -l)" -gt "$before" ] && grep -l "webhook.test" "$SINK"/http-*.json >/dev/null'
check "filtrage par type d'événement" '! grep -l "\"path\": \"/ok\"" "$SINK"/http-*.json | xargs grep -l "x-vigie-event\": \"assignment.created" >/dev/null'

echo "Export syslog"
check "journal d'audit envoyé en syslog RFC 5424" 'grep -q "^<109>1 .* vigie - auth.login - {" "$SINK/syslog.log"'
check "position de l'export conservée" '[ "$(sql "SELECT last_audit > 0 FROM siem_cursor")" = t ]'

echo "Droits"
check "collaborateur : page interdite (403)" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$L" "$BASE/admin/integrations")" = 403 ]'
PREFIX=$(sql "SELECT left(token_hash, 12) FROM api_tokens WHERE label='Lecture'")
a -o /dev/null "$BASE/admin/integrations/tokens/revoke" -d "prefix=$PREFIX"
check "jeton révoqué : 401" '[ "$(api "$READ" "$BASE/api/v1/me")" = 401 ]'

[ "$FAILED" = 0 ] && echo && echo "Tous les tests d'intégration sont passés." || { echo; echo "Échec de tests d'intégration."; exit 1; }
