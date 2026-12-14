#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Revendeurs : vue d'ensemble des clients, sièges et repère anonyme.
#
# Prérequis : instance où le test de fumée a tourné.
# Usage : BASE=… PSQL=… scripts/reseller-test.sh
set -u

BASE="${BASE:-http://localhost:8080}"
PSQL="${PSQL:-psql postgres://vigie:vigie@localhost:5432/vigie}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
FAILED=0
pass() { printf '  \033[32m✓\033[0m %s\n' "$1"; }
fail() { printf '  \033[31m✗\033[0m %s\n' "$1"; FAILED=1; }
check() { if eval "$2"; then pass "$1"; else fail "$1"; fi; }
sql() { $PSQL -tA -c "$1" 2>&1; }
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
HASH=$(sql "SELECT password_hash FROM users WHERE email='admin@exemple.fr'")
SECRET=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP

sql "UPDATE tenants SET is_reseller = TRUE WHERE slug='default'" >/dev/null
PARENT=$(sql "SELECT id FROM tenants WHERE slug='default'")
for n in 1 2 3 4; do
  T=$(sql "INSERT INTO tenants (parent_id, slug, name) VALUES ('$PARENT', 'rv$n', 'Client $n') RETURNING id" | head -1)
  sql "INSERT INTO tenant_domains (tenant_id, domain, verified) VALUES ('$T', 'rv$n.test', TRUE)" >/dev/null
  sql "INSERT INTO users (tenant_id, email, name, department, role) VALUES ('$T', 'equipe$n@rv$n.test', 'Équipe $n', 'Général', 'learner')" >/dev/null
done
sql "INSERT INTO users (tenant_id, email, name, department, role, password_hash, totp_enabled, totp_secret) SELECT id, 'admin@rv1.test', 'Admin RV1', 'Général', 'admin', '$HASH', TRUE, '$SECRET' FROM tenants WHERE slug='rv1'" >/dev/null
C="$TMP/c"; c() { curl -s -b "$C" -c "$C" -H "Host: rv1.test" "$@"; }
c -o /dev/null "$BASE/login" -d email=admin@rv1.test -d password=une-phrase-de-passe-solide
next_step; c -o /dev/null "$BASE/login/mfa" -d "code=$(totp $SECRET)"

echo "Vue d'ensemble"
page=$(a "$BASE/admin/tenants/overview")
check "clients et indicateurs consolidés" 'for n in 1 2 3 4; do grep -q "Client $n" <<<"$page" || exit 1; done; grep -q "comptes actifs sur" <<<"$page"'
check "réservée aux revendeurs" '[ "$(c -o /dev/null -w "%{http_code}" "$BASE/admin/tenants/overview")" = 403 ]'

echo "Licences par module"
sql "UPDATE tenants SET licensed_modules = '{formation}' WHERE slug='rv2'" >/dev/null
sql "UPDATE tenants SET name = '=HYPERLINK(1)' WHERE slug='rv3'" >/dev/null
page=$(a "$BASE/admin/tenants/overview")
check "licences par module dans la vue d'ensemble" 'grep -q "Licences par module" <<<"$page" && tr -d "\n" <<<"$page" | grep -qE "Formation</th><td class=\"num\">4</td><td class=\"num\">5</td>" && tr -d "\n" <<<"$page" | grep -qE "Simulations</th><td class=\"num\">3</td><td class=\"num\">4</td>"'
csv=$(a "$BASE/admin/tenants/licences.csv")
check "export CSV : une ligne par client et par module actif" 'grep -q "^\"Client 1\";\"rv1\";\"formation\";2;" <<<"$csv" && ! grep -q "rv2\";\"simulations" <<<"$csv" && grep -q "rv2\";\"formation\";1;" <<<"$csv"'
check "export CSV : pas de formule interprétée" 'grep -q "^\"'"'"'=HYPERLINK(1)\"" <<<"$csv"'
check "export réservé aux revendeurs" '[ "$(c -o /dev/null -w "%{http_code}" "$BASE/admin/tenants/licences.csv")" = 403 ]'
sql "UPDATE tenants SET licensed_modules = NULL WHERE slug='rv2'; UPDATE tenants SET name = 'Client 3' WHERE slug='rv3'" >/dev/null

echo "Sièges"
a -o /dev/null "$BASE/admin/tenants/rv1/seats" -d seats=3
check "plafond enregistré et affiché" '[ "$(sql "SELECT seat_limit FROM tenants WHERE slug='"'"'rv1'"'"'")" = 3 ] && a "$BASE/admin/tenants" | grep -q "2 / 3"'
check "valeur invalide refusée" '[ "$(code -b "$A" "$BASE/admin/tenants/rv1/seats" -d seats=-4)" = 400 ]'
check "un autre espace : 404" '[ "$(code -b "$A" "$BASE/admin/tenants/default/seats" -d seats=2)" = 404 ]'
check "ajout dans la limite" 'c "$BASE/admin/users" -d email=trois@rv1.test -d name=Trois | grep -q "trois@rv1.test"'
check "ajout au-delà refusé avec un message clair" 'c "$BASE/admin/users" -d email=quatre@rv1.test -d name=Quatre | grep -q "Nombre maximal de comptes actifs atteint pour votre offre (3)" && [ "$(sql "SELECT count(*) FROM users WHERE email='"'"'quatre@rv1.test'"'"'")" = 0 ]'
check "import arrêté à la limite" 'c "$BASE/admin/users/import" --data-urlencode $'"'"'csv=cinq@rv1.test;Cinq;;\nsix@rv1.test;Six;;'"'"' | grep -q "import arrêté"'
c -o /dev/null -X POST "$BASE/admin/users/$(sql "SELECT id FROM users WHERE email='trois@rv1.test'")/deactivate"
c -o /dev/null "$BASE/admin/users" -d email=sept@rv1.test -d name=Sept
check "réactivation refusée quand le plafond est atteint" 'sql "UPDATE users SET is_active = TRUE WHERE email='"'"'trois@rv1.test'"'"'" | grep -q "vigie:seat_limit"'
a -o /dev/null "$BASE/admin/tenants/rv1/seats" -d seats=
check "plafond retiré : illimité" '[ -z "$(sql "SELECT seat_limit FROM tenants WHERE slug='"'"'rv1'"'"'")" ] && c "$BASE/admin/users" -d email=huit@rv1.test -d name=Huit | grep -q "huit@rv1.test"'

echo "Repère anonyme"
dash=$(c "$BASE/dashboard")
check "médiane des trois autres clients, sans leur nom" 'grep -q "Repère anonyme" <<<"$dash" && grep -q "Médiane de 3 autres organisations" <<<"$dash" && ! grep -q "Client 2" <<<"$dash"'
sql "DELETE FROM tenants WHERE slug='rv4'" >/dev/null
check "moins de trois autres clients : pas de repère" '! c "$BASE/dashboard" | grep -q "Repère anonyme"'
check "espace sans revendeur : pas de repère" '! a "$BASE/dashboard" | grep -q "Repère anonyme"'

echo "Bibliothèque partagée"
COURSE=$(sql "INSERT INTO courses (tenant_id, title, summary, content_html, published) VALUES ('$PARENT', 'Module du revendeur', 'x', '<p>x</p>', TRUE) RETURNING id" | head -1)
TPL=$(sql "INSERT INTO phishing_templates (tenant_id, name, subject, sender_name, body_html) VALUES ('$PARENT', 'Modèle du revendeur', 'Objet', 'Service', '<p>{{link}}</p>') RETURNING id" | head -1)
check "non partagé : invisible chez le client" '! c "$BASE/admin/content" | grep -q "Module du revendeur"'
check "bouton de partage proposé au revendeur" 'a "$BASE/admin/content" | grep -q "/admin/content/courses/$COURSE/share"'
a -o /dev/null "$BASE/admin/content/courses/$COURSE/share" -d shared=1
a -o /dev/null "$BASE/admin/content/templates/$TPL/share" -d shared=1
check "partagé : dans le catalogue du client et sa formation" 'c "$BASE/admin/content" | grep -q "Module du revendeur" && c "$BASE/training" | grep -q "Module du revendeur"'
check "modèle partagé proposé pour une campagne" 'c "$BASE/phishing/new" | grep -q "Modèle du revendeur"'
check "le client ne peut ni le modifier ni le partager" '[ "$(c -o /dev/null -w "%{http_code}" "$BASE/admin/content/courses/$COURSE")" = 404 ] && [ "$(c -o /dev/null -w "%{http_code}" "$BASE/admin/content/courses/$COURSE/share" -d shared=0)" = 403 ]'
check "le client peut le dupliquer" '[ "$(c -o /dev/null -w "%{http_code}" -X POST "$BASE/admin/content/courses/$COURSE/duplicate")" = 303 ] && [ "$(sql "SELECT count(*) FROM courses c JOIN tenants t ON t.id = c.tenant_id WHERE t.slug='"'"'rv1'"'"' AND c.title='"'"'Module du revendeur (copie)'"'"'")" = 1 ]'
check "invisible pour un espace sans ce revendeur" '! a "$BASE/admin/content" | grep -q "Module du revendeur (copie)"'
a -o /dev/null "$BASE/admin/content/courses/$COURSE/share" -d shared=0
check "partage retiré" '! c "$BASE/training" | grep -q "Module du revendeur</"'
sql "DELETE FROM courses WHERE id='$COURSE'; DELETE FROM phishing_templates WHERE id='$TPL'" >/dev/null

sql "DELETE FROM tenants WHERE slug IN ('rv1','rv2','rv3')" >/dev/null
exit $FAILED
