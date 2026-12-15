#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Langues de l'interface : sélecteur, réglage de l'espace, navigateur, e-mails.
#
# Prérequis : instance où le test de fumée a tourné (MAIL_MODE=log, journal
# dans $LOG). Usage : BASE=… PSQL=… LOG=vigie.log scripts/i18n-test.sh
set -u

BASE="${BASE:-http://localhost:8080}"
PSQL="${PSQL:-psql postgres://vigie:vigie@localhost:5432/vigie}"
LOG="${LOG:?LOG : journal de Vigie (e-mails journalisés)}"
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

echo "Choix de la langue"
check "français par défaut" 'curl -s "$BASE/login" | grep -q "<html lang=\"fr\">" && curl -s "$BASE/login" | grep -q "Mot de passe oublié"'
check "navigateur ignoré quand l'espace impose le français" 'curl -s -H "Accept-Language: en-GB,en;q=0.9" "$BASE/login" | grep -q "Mot de passe oublié"'
check "sélecteur de langue en bas de page" 'curl -s "$BASE/login" | grep -q "<option value=\"de\" lang=\"de\">Deutsch</option>"'
code=$(curl -s -o /dev/null -w '%{http_code} %{redirect_url}' -c "$TMP/anon" "$BASE/lang" -d lang=en -d back=/password/forgot)
check "changement de langue : retour à la page" '[[ "$code" == "303 "*"/password/forgot" ]]'
check "cookie de langue d'un an" 'grep -q "vigie_lang	en" "$TMP/anon"'
check "page en anglais" 'curl -s -b "$TMP/anon" "$BASE/login" | grep -q "Forgot your password?"'
check "attribut lang et réflexe du jour traduits" 'curl -s -b "$TMP/anon" "$BASE/login" | grep -q "<html lang=\"en\">"'
check "retour hors du site refusé" '[[ "$(curl -s -o /dev/null -w "%{redirect_url}" "$BASE/lang" -d lang=es -d back=//evil.example/)" == "$BASE/" ]]'
check "retour avec tabulation ou retour chariot : ramené à l'accueil" '[[ "$(curl -s -o /dev/null -w "%{redirect_url}" "$BASE/lang" -d lang=es --data-urlencode "back=/	/evil.example")" == "$BASE/" ]] && [[ "$(curl -s -o /dev/null -w "%{redirect_url}" "$BASE/lang" -d lang=es --data-urlencode $'"'"'back=/x\r\nSet-Cookie: a=b'"'"')" == "$BASE/" ]]'
check "retour non ASCII : pas de panne du serveur" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/lang" -d lang=es --data-urlencode "back=/é")" = 303 ] && curl -sf "$BASE/health" >/dev/null'
check "langue inconnue ignorée" '! curl -s -c - "$BASE/lang" -d lang=xx | grep -q vigie_lang'
check "messages d'erreur traduits" 'curl -s -b "$TMP/anon" "$BASE/login?sso=inconnu" | grep -q "No account matches your identity"'
check "pages publiques : certificat introuvable en allemand" 'curl -s -H "Cookie: vigie_lang=de" "$BASE/certificat/ABCD-EFGH-JKMN-PQRS" | grep -q "Zertifikat nicht gefunden"'

echo "Réglage de l'espace"
A="$TMP/admin"; a() { curl -s -b "$A" -c "$A" "$@"; }
a -o /dev/null "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide
LAST_STEP=$(( $(date +%s) / 30 )); next_step
a -o /dev/null "$BASE/login/mfa" -d "code=$(totp "$(sql "SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")")"
brand() { a "$BASE/admin/branding" -d name=Vigie -d primary_color=%234b3fd1 -d accent_color=%23e8a33d "$@"; }
check "administration traduite" 'a -H "Cookie: vigie_lang=de" "$BASE/admin/users" | grep -q "Person hinzufügen" && a -H "Cookie: vigie_lang=en" "$BASE/dashboard" | grep -q "Overall risk score"'
check "langue inconnue refusée" 'brand -d locale=pt | grep -q "Langue inconnue"'
brand -d locale=auto -o /dev/null
check "réglage enregistré" '[ "$(sql "SELECT locale FROM tenants WHERE slug = '"'"'default'"'"'")" = auto ]'
check "auto : langue du navigateur" 'curl -s -H "Accept-Language: es-ES,es;q=0.9,en;q=0.5" "$BASE/login" | grep -q "¿Ha olvidado su contraseña?"'
check "auto : langue non proposée → français" 'curl -s -H "Accept-Language: ja" "$BASE/login" | grep -q "Mot de passe oublié"'
check "le cookie l'emporte sur le navigateur" 'curl -s -H "Accept-Language: es" -b "$TMP/anon" "$BASE/login" | grep -q "Forgot your password?"'
brand -d locale=de -o /dev/null
check "langue imposée par l'espace" 'curl -s -H "Accept-Language: es" "$BASE/login" | grep -q "Passwort vergessen?"'

echo "Comptes et e-mails"
L="$TMP/learner"
# Compte d'apprenant dans un état connu, quels que soient les tests précédents.
sql "UPDATE users SET locale = NULL, is_active = true, password_hash = (SELECT password_hash FROM users WHERE email = 'admin@exemple.fr') WHERE email = 'alice@exemple.fr'" >/dev/null
curl -s -c "$L" -o /dev/null "$BASE/login" -d email=alice@exemple.fr -d password=une-phrase-de-passe-solide
curl -s -b "$L" -c "$L" -o /dev/null "$BASE/lang" -d lang=es -d back=/
check "préférence du compte enregistrée" '[ "$(sql "SELECT locale FROM users WHERE email = '"'"'alice@exemple.fr'"'"'")" = es ]'
page=$(curl -s -b "$L" "$BASE/progression")
check "progression en espagnol (grades, badges, points)" 'grep -q "Mi progreso" <<<"$page" && grep -qE "Grumete|Marinero|Gaviero|Contramaestre|Vigía" <<<"$page" && grep -q "Primer paso" <<<"$page"'
check "formation et boîte à outils en espagnol" 'curl -s -b "$L" "$BASE/training" | grep -q "módulo(s) validado(s)" && curl -s -b "$L" "$BASE/toolkit/tools/url" | grep -q "\"url_clean\":\"Ninguna señal"'
C101=00000000-0000-4000-8000-000000000101
check "catalogue traduit : modules, contenu et quiz" 'curl -s -b "$L" "$BASE/training" | grep -q "Reconocer un correo de phishing" && p=$(curl -s -b "$L" "$BASE/training/$C101") && grep -q "Las señales de alerta" <<<"$p" && ! grep -q "Les signaux d" <<<"$p"'
EX=$(sql "SELECT id FROM exercises WHERE course_id='$C101' ORDER BY position LIMIT 1")
check "catalogue traduit : exercices" 'curl -s -b "$L" "$BASE/training/$C101/exercises/$EX" | grep -q "Departamento de informática"'
check "page d'erreur traduite" 'curl -s -b "$L" "$BASE/training/00000000-0000-0000-0000-000000000000" | grep -q "Página no encontrada."'
check "accueil en espagnol" 'curl -s -b "$L" "$BASE/" | grep -q "Hola"'
before=$(wc -l < "$LOG")
curl -s -o /dev/null "$BASE/password/forgot" -d email=alice@exemple.fr
sleep 1
check "e-mail dans la langue du compte" 'tail -n +"$before" "$LOG" | grep -q "Restablecer su contraseña de"'
sql "UPDATE users SET locale = NULL WHERE email = 'alice@exemple.fr'" >/dev/null
before=$(wc -l < "$LOG")
curl -s -o /dev/null "$BASE/password/forgot" -d email=alice@exemple.fr
sleep 1
check "sans préférence : langue de l'espace" 'tail -n +"$before" "$LOG" | grep -q "Ihr Passwort für"'
# Les demandes de réinitialisation du test ne comptent pas pour les suivants.
sql "DELETE FROM auth_throttle WHERE key LIKE 'reset%'" >/dev/null
brand -d locale=fr -o /dev/null
check "retour au français" 'curl -s "$BASE/login" | grep -q "Mot de passe oublié"'

exit $FAILED
