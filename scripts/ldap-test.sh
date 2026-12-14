#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Satellite « Synchronisation LDAP » (pont LDAP → SCIM), annuaire simulé.
#
# Prérequis : instance où le test de fumée a tourné, lancée avec
#   EXTENSIONS='[{"slug":"ldap","name":"Synchronisation LDAP","url":"http://127.0.0.1:9600","menu":"Annuaire","roles":["admin"]}]'
#   EXTENSION_SECRET_LDAP=…
# et le satellite : LDAP_MOCK_FILE=$MOCK LDAP_ALLOWED_HOSTS=exemple.fr PORT=9600 … python3 satellites/ldap/app.py
# Usage : BASE=… PSQL=… MOCK=… LDAPDB=<DATA_DIR>/ldap.db EXTENSION_SECRET_LDAP=… scripts/ldap-test.sh
set -u

BASE="${BASE:-http://localhost:8080}"
PSQL="${PSQL:-psql postgres://vigie:vigie@localhost:5432/vigie}"
MOCK="${MOCK:?MOCK : fichier JSON de l annuaire simulé}"
LDAPDB="${LDAPDB:?LDAPDB : base SQLite du satellite}"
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
form=(-d bind_dn=cn=vigie,ou=services,dc=exemple,dc=fr -d base_dn=ou=people,dc=exemple,dc=fr --data-urlencode "user_filter=(&(objectClass=person)(mail=*))" -d sync_groups=on -d interval_minutes=1440)

echo "Configuration"
check "page de l'annuaire" 'a "$BASE/m/ldap/" | grep -q "Synchronisation LDAP"'
check "annuaire non autorisé par l'opérateur refusé" 'a "$BASE/m/ldap/" -d url=ldaps://dc.autre.example "${form[@]}" -d password=x | grep -q "pas autorisé"'
check "schéma autre que LDAP refusé" 'a "$BASE/m/ldap/" -d url=http://dc1.exemple.fr "${form[@]}" -d password=x | grep -q "ldaps:// ou ldap://"'
check "mauvais mot de passe : connexion refusée" 'a "$BASE/m/ldap/" -d url=ldaps://dc1.exemple.fr "${form[@]}" -d password=faux | grep -q "Connexion impossible"'
check "configuration enregistrée après test de connexion" 'a "$BASE/m/ldap/" -d url=ldaps://dc1.exemple.fr "${form[@]}" -d password=mot-de-passe-de-liaison | grep -q "Connexion réussie"'
stored() { python3 -c "import sqlite3,sys; print(sqlite3.connect(sys.argv[1]).execute('SELECT password FROM settings').fetchone()[0])" "$LDAPDB"; }
check "mot de passe chiffré au repos" '! stored | grep -q "mot-de-passe" && [ -n "$(stored)" ]'

echo "Synchronisation"
page=$(a -X POST "$BASE/m/ldap/run")
check "3 comptes créés, 2 groupes (entrée sans adresse ignorée)" 'grep -q "3 compte(s) créé(s), 0 mis à jour, 0 désactivé(s), 2 groupe(s)" <<<"$page"'
check "comptes, services, téléphones et identifiants externes" '[ "$(sql "SELECT email || '"'"'|'"'"' || department || '"'"'|'"'"' || coalesce(phone,'"'"''"'"') || '"'"'|'"'"' || scim_external_id FROM users WHERE email='"'"'lea.martin@exemple.fr'"'"'")" = "lea.martin@exemple.fr|Sécurité|+33611111111|ldap:u-lea" ]'
check "groupes et membres" '[ "$(sql "SELECT count(*) FROM scim_group_members m JOIN scim_groups g ON g.id = m.group_id WHERE g.display_name='"'"'GG-Tous'"'"'")" = 3 ]'
GID=$(sql "SELECT id FROM scim_groups WHERE display_name='GG-Securite'")
a -o /dev/null "$BASE/admin/scim/groups/$GID" -d role=manager
check "association groupe → rôle appliquée" '[ "$(sql "SELECT role FROM users WHERE email='"'"'lea.martin@exemple.fr'"'"'")" = manager ]'

echo "Évolutions de l'annuaire"
cp "$MOCK" "$TMP/orig.json"
python3 - "$MOCK" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
d["entries"] = [e for e in d["entries"] if "ines" not in e["dn"]]
for e in d["entries"]:
    if "noe" in e["dn"]:
        e["attributes"]["department"] = "Direction"
json.dump(d, open(sys.argv[1], "w"))
PY
page=$(a -X POST "$BASE/m/ldap/run")
cp "$TMP/orig.json" "$MOCK"
check "mise à jour et désactivation" 'grep -q "0 compte(s) créé(s), 2 mis à jour, 1 désactivé(s)" <<<"$page"'
check "compte disparu de l'annuaire désactivé" '[ "$(sql "SELECT is_active FROM users WHERE email='"'"'ines.petit@exemple.fr'"'"'")" = f ] && [ "$(sql "SELECT department FROM users WHERE email='"'"'noe.durand@exemple.fr'"'"'")" = Direction ]'
check "comptes hors annuaire jamais touchés" '[ "$(sql "SELECT is_active FROM users WHERE email='"'"'alice@exemple.fr'"'"'")" = t ] && [ "$(sql "SELECT is_active FROM users WHERE email='"'"'admin@exemple.fr'"'"'")" = t ]'

echo "Droits"
HASH=$(sql "SELECT password_hash FROM users WHERE email='admin@exemple.fr'")
sql "UPDATE users SET password_hash='$HASH', role='learner', is_active=TRUE, totp_enabled=FALSE WHERE email='bob@exemple.fr'" >/dev/null
B="$TMP/b"; curl -s -o /dev/null -b "$B" -c "$B" "$BASE/login" -d email=bob@exemple.fr -d password=une-phrase-de-passe-solide
check "réservé aux administrateurs" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$B" "$BASE/m/ldap/")" = 403 ]'
TENANT=$(sql "SELECT t.slug FROM tenants t JOIN users u ON u.tenant_id = t.id WHERE u.email='admin@exemple.fr'")
ext_auth() { python3 -c "import hmac,hashlib,secrets,sys,time; t=int(time.time()); n=secrets.token_urlsafe(18); print('Extension ldap:%d:%s:%s' % (t, n, hmac.new(sys.argv[1].encode(), ('ldap:%s:%d:%s' % (sys.argv[2], t, n)).encode(), hashlib.sha256).hexdigest()))" "$EXTENSION_SECRET_LDAP" "$TENANT"; }
scim_code() { curl -s -o /dev/null -w '%{http_code}' -H "Authorization: $(ext_auth)" "$BASE/scim/v2/Users?count=1"; }
check "SCIM accepté pour le satellite actif" '[ "$(scim_code)" = 200 ]'
a -o /dev/null "$BASE/admin/modules" -d module=formation -d module=simulations -d module=boite_a_outils -d module=tableau_de_bord
check "SCIM refusé quand le satellite est désactivé" '[ "$(scim_code)" = 401 ]'
a -o /dev/null "$BASE/admin/modules" -d module=formation -d module=simulations -d module=boite_a_outils -d module=tableau_de_bord -d module=ext:ldap
a -o /dev/null -X POST "$BASE/m/ldap/delete"

exit $FAILED
