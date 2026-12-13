#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Bouton « Signaler » (Outlook, Gmail) et délai moyen de signalement.
#
# Prérequis : instance où le test de fumée a tourné.
# Usage : BASE=… PSQL=… scripts/report-test.sh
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
code() { curl -s -o /dev/null -w '%{http_code}' "$@"; }
report() { curl -s -o "$TMP/r" -w '%{http_code}' -H 'Content-Type: application/json' -d "$2" "$BASE/addin/report/$1"; }
result() { python3 -c "import json,sys; print(json.load(open(sys.argv[1])).get('result'))" "$TMP/r"; }

# Une campagne en cours pour le service Finance.
TPL=$(sql "SELECT id FROM phishing_templates WHERE tenant_id IS NULL ORDER BY name LIMIT 1")
a -o /dev/null "$BASE/phishing/new" -d name=Signalements -d "template_id=$TPL" -d department=Finance
CID=$(sql "SELECT id FROM phishing_campaigns WHERE name='Signalements'")
a -o /dev/null -X POST "$BASE/phishing/$CID/launch"
sql "UPDATE phishing_targets SET sent_at = now() - interval '14 minutes' WHERE campaign_id = '$CID'" >/dev/null
T1=$(sql "SELECT token FROM phishing_targets pt JOIN users u ON u.id = pt.user_id WHERE campaign_id='$CID' AND u.email='alice@exemple.fr'")
T2=$(sql "SELECT token FROM phishing_targets pt JOIN users u ON u.id = pt.user_id WHERE campaign_id='$CID' AND u.email='bob@exemple.fr'")

echo "Installation"
page=$(a "$BASE/phishing/reports")
KEY=$(grep -o '<code class="secret">[0-9a-f]*' <<<"$page" | sed 's/.*>//')
check "clé de signalement et instructions pour l'administrateur" '[ ${#KEY} = 48 ] && grep -q "Charger des applications personnalisées" <<<"$page"'
a -o "$TMP/m.xml" "$BASE/addin/outlook/manifest.xml"
check "manifeste Outlook bien formé, avec la clé" 'python3 -c "import sys,xml.dom.minidom as m; m.parse(sys.argv[1])" "$TMP/m.xml" && grep -q "/addin/outlook/$KEY/commands.html" "$TMP/m.xml"'
curl -s -D "$TMP/h" -o "$TMP/cmd" "$BASE/addin/outlook/$KEY/commands.html"
check "page du bouton : Office.js autorisé, affichable dans Outlook seulement" 'grep -qi "frame-ancestors https://outlook.office.com" "$TMP/h" && ! grep -qi "^x-frame-options" "$TMP/h" && grep -q "/static/addin/outlook.js" "$TMP/cmd"'
check "mauvaise clé : 404" '[ "$(code "$BASE/addin/outlook/0000/commands.html")" = 404 ] && [ "$(report 0000 "{}")" = 404 ]'
check "autres pages toujours protégées contre l'affichage en cadre" 'curl -s -D - -o /dev/null "$BASE/login" | grep -qi "x-frame-options: DENY"'

echo "Signalements"
check "simulation reconnue par l'en-tête (Outlook)" '[ "$(report "$KEY" "{\"source\":\"outlook\",\"headers\":\"Received: x\r\nX-Vigie-Simulation: $T1\r\nSubject: y\",\"reporter\":\"alice@exemple.fr\"}")" = 200 ] && [ "$(result)" = simulation ]'
check "simulation reconnue par le jeton (Gmail)" '[ "$(report "$KEY" "{\"source\":\"gmail\",\"token\":\"$T2\"}")" = 200 ] && [ "$(result)" = simulation ]'
check "signalements comptés dans la campagne" '[ "$(sql "SELECT count(reported_at) FROM phishing_targets WHERE campaign_id='"'"'$CID'"'"'")" = 2 ]'
check "délai moyen affiché (campagne et tableau de bord)" 'a "$BASE/phishing/$CID" | grep -q "<strong>14 min</strong>délai moyen" && a "$BASE/dashboard" | grep -q "délai moyen de signalement"'
check "message suspect réel enregistré" '[ "$(report "$KEY" "{\"source\":\"outlook\",\"subject\":\"Facture <script>x</script>\",\"from\":\"pirate@exemple.com\",\"reporter\":\"bob@exemple.fr\",\"headers\":\"From: pirate@exemple.com\"}")" = 200 ] && [ "$(result)" = recorded ] && [ "$(sql "SELECT count(*) FROM suspicious_reports")" = 1 ]'
check "jeton inconnu : traité comme un message suspect" '[ "$(report "$KEY" "{\"source\":\"gmail\",\"token\":\"$(printf f%.0s $(seq 64))\",\"subject\":\"Autre\"}")" = 200 ] && [ "$(result)" = recorded ]'
page=$(a "$BASE/phishing/reports")
check "liste des signalements, contenu échappé" 'grep -q "Facture &lt;script&gt;" <<<"$page" && grep -q "pirate@exemple.com" <<<"$page"'
RID=$(sql "SELECT id FROM suspicious_reports WHERE subject LIKE 'Facture%'")
a -o /dev/null -X POST "$BASE/phishing/reports/$RID/handled"
check "marqué comme traité" '[ -n "$(sql "SELECT handled_at FROM suspicious_reports WHERE id=$RID")" ]'

echo "Droits et clé"
HASH=$(sql "SELECT password_hash FROM users WHERE email='admin@exemple.fr'")
sql "UPDATE users SET password_hash='$HASH', role='manager', is_active=TRUE, totp_enabled=TRUE, totp_secret='JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP' WHERE email='chloe@exemple.fr'" >/dev/null
M="$TMP/m"; curl -s -o /dev/null -b "$M" -c "$M" "$BASE/login" -d email=chloe@exemple.fr -d password=une-phrase-de-passe-solide
next_step; curl -s -o /dev/null -b "$M" -c "$M" "$BASE/login/mfa" -d "code=$(totp JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP)"
check "responsable : consultation sans la clé ni changement" 'p=$(curl -s -b "$M" "$BASE/phishing/reports"); grep -q "Facture" <<<"$p" && ! grep -q "$KEY" <<<"$p" && [ "$(code -b "$M" -X POST "$BASE/phishing/reports/key")" = 403 ]'
a -o /dev/null -X POST "$BASE/phishing/reports/key"
check "nouvelle clé : l'ancienne ne fonctionne plus" '[ "$(report "$KEY" "{}")" = 404 ] && [ "$(sql "SELECT count(*) FROM audit_log WHERE action='"'"'report.key_rotated'"'"'")" = 1 ]'
NEW=$(sql "SELECT report_key FROM tenants t JOIN users u ON u.tenant_id = t.id WHERE u.email='admin@exemple.fr'")
a -o /dev/null "$BASE/admin/modules" -d module=formation -d module=boite_a_outils -d module=tableau_de_bord
check "module Simulations désactivé : bouton inactif" '[ "$(report "$NEW" "{}")" = 404 ]'
a -o /dev/null "$BASE/admin/modules" -d module=formation -d module=simulations -d module=boite_a_outils -d module=tableau_de_bord

# Remise en état pour les tests suivants.
sql "UPDATE users SET totp_enabled=FALSE, totp_secret=NULL WHERE email='chloe@exemple.fr'" >/dev/null

exit $FAILED
