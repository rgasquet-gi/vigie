#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Test de fumée de bout en bout sur une instance vierge.
# Usage : BASE=http://localhost:8080 PSQL="psql postgres://vigie:vigie@localhost:5432/vigie" scripts/smoke-test.sh
# Prérequis : curl, python3, psql. L'instance doit être vierge (aucun utilisateur).
# Pas de pipefail : « commande | grep -q motif » doit valoir le statut de grep.
# grep -q ferme le tube dès la première occurrence, et curl, interrompu,
# échouerait alors au hasard sur les pages longues.
set -eu

BASE="${BASE:-http://localhost:8080}"
PSQL="${PSQL:-psql postgres://vigie:vigie@localhost:5432/vigie}"
JAR="$(mktemp)"
trap 'rm -f "$JAR"' EXIT
pass() { printf '  \033[32m✓\033[0m %s\n' "$1"; }
fail() { printf '  \033[31m✗\033[0m %s\n' "$1"; exit 1; }

# Code TOTP courant (RFC 6238) calculé sans dépendance externe.
totp() {
  python3 - "$1" <<'PY'
import base64, hmac, hashlib, struct, sys, time
key = base64.b32decode(sys.argv[1] + "=" * (-len(sys.argv[1]) % 8))
h = hmac.new(key, struct.pack(">Q", int(time.time()) // 30), hashlib.sha1).digest()
o = h[-1] & 15
print("%06d" % ((struct.unpack(">I", h[o:o + 4])[0] & 0x7fffffff) % 1000000))
PY
}
# Un code TOTP ne sert qu'une fois (anti-rejeu) : avant chaque code, attendre
# un pas de temps neuf. À appeler hors de $(...) pour conserver LAST_STEP.
LAST_STEP=0
next_step() {
  while [ "$(( $(date +%s) / 30 ))" -le "$LAST_STEP" ]; do sleep 1; done
  LAST_STEP=$(( $(date +%s) / 30 ))
}
get()  { curl -s -b "$JAR" -c "$JAR" "$BASE$1"; }
post() { curl -s -X POST -b "$JAR" -c "$JAR" -o /dev/null -w '%{http_code} %{redirect_url}' "$BASE$1" "${@:2}"; }

echo "Santé"
[ "$(curl -s "$BASE/health")" = ok ] && pass "/health" || fail "/health"

echo "Authentification"
get /login | grep -q "Créer le compte administrateur" && pass "instance vierge : inscription proposée" || fail "lien d'inscription"
r=$(post /register -d name=Admin -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide)
[[ "$r" == 303*"/account/mfa" ]] && pass "premier administrateur créé → enrôlement MFA" || fail "register ($r)"
[[ "$(post /phishing)" == 303*"/account/mfa" ]] 2>/dev/null || true
code=$(curl -s -b "$JAR" -o /dev/null -w '%{redirect_url}' "$BASE/dashboard")
[[ "$code" == *"/account/mfa" ]] && pass "MFA exigée pour les pages privilégiées" || fail "MFA non exigée ($code)"
SECRET=$(get /account/mfa | grep -o '<code class="secret">[A-Z2-7]*' | sed 's/.*>//')
[ -n "$SECRET" ] && pass "secret TOTP affiché" || fail "secret TOTP"
get /account/mfa >/dev/null
next_step
curl -s -b "$JAR" -c "$JAR" "$BASE/account/mfa" -d "code=$(totp "$SECRET")" | grep -q "est activée" && pass "MFA activée" || fail "activation MFA"
r=$(post /register -d name=X -d email=x@exemple.fr -d password=une-phrase-de-passe-solide); [[ "$r" == 403* ]] && pass "second bootstrap refusé" || fail "bootstrap ($r)"

echo "Utilisateurs (import CSV)"
CSV=$'email;nom;service;role\nalice@exemple.fr;Alice Martin;Finance;learner\nbob@exemple.fr;Bob Durand;Finance;learner\nchloe@exemple.fr;Chloé Petit;RH;manager\nmauvais;X;Y;learner'
out=$(curl -s -b "$JAR" -c "$JAR" "$BASE/admin/users/import" --data-urlencode "csv=$CSV")
echo "$out" | grep -q "3 créé(s)" && pass "3 comptes importés" || fail "import CSV"
echo "$out" | grep -q "Ligne 5" && pass "ligne invalide signalée" || fail "erreur de ligne"
[ "$(grep -o '/invitation/[0-9a-f]\{64\}' <<<"$out" | sort -u | wc -l)" = 3 ] && pass "3 liens d'activation affichés (MAIL_MODE=log)" || fail "liens d'activation"
LINK=$(grep -o '/invitation/[0-9a-f]\{64\}' <<<"$out" | head -1)
get "$LINK" | grep -q "Activer mon compte" && pass "page d'activation" || fail "page d'activation"
r=$(curl -s "$BASE$LINK" -d password=court -d confirm=court); echo "$r" | grep -q "12 caractères" && pass "mot de passe trop court refusé" || fail "politique de mot de passe"
r=$(curl -s "$BASE$LINK" -d password=alice-phrase-solide -d confirm=alice-phrase-solide); echo "$r" | grep -q "Compte activé" && pass "compte activé" || fail "activation"
r=$(curl -s -o /dev/null -w '%{redirect_url}' "$BASE/login" -d email=alice@exemple.fr -d password=alice-phrase-solide); [[ "$r" == */ ]] && pass "connexion avec le mot de passe choisi" || fail "connexion après activation ($r)"
get /admin/users | grep -q "invité" && pass "comptes en attente signalés" || fail "statut invité"
get /password/forgot | grep -q "Recevoir le lien" && pass "page mot de passe oublié" || fail "mot de passe oublié"

echo "Formation"
COURSE=00000000-0000-4000-8000-000000000101
get "/training/$COURSE" | grep -q "Reconnaître un e-mail" && pass "cours affiché" || fail "cours"
Q=( $($PSQL -tA -c "SELECT id || ':' || correct_index FROM quiz_questions WHERE course_id='$COURSE' ORDER BY position") )
args=(); for q in "${Q[@]}"; do args+=(-d "q_${q%%:*}=${q##*:}"); done
curl -s -b "$JAR" "$BASE/training/$COURSE/quiz" "${args[@]}" | grep -q "module validé avec 100" && pass "quiz réussi à 100 %" || fail "quiz"
get /training | grep -q "1 module(s) validé(s)" && pass "progression enregistrée" || fail "progression"

echo "Gamification et exercices"
r=$(curl -s -b "$JAR" "$BASE/training/$COURSE/quiz" "${args[@]}")
echo "$r" | grep -q "Bien joué" && fail "récompense attribuée deux fois" || pass "aucune récompense en double au 2e passage"
get /progression | grep -q "Matelot" && pass "grade Matelot (100 + 50 + 2 badges)" || fail "grade"
get /progression | grep -q "Premier pas" && pass "page de progression et badges" || fail "progression"
get "/training/$COURSE" | grep -q 'anim-hook' && pass "animation intégrée au module" || fail "animation"
get "/training/$COURSE" | grep -q 'style=' && fail "style en ligne dans un module (CSP)" || pass "aucun style en ligne dans les modules"
SPOT=$($PSQL -tA -c "SELECT id FROM exercises WHERE course_id='$COURSE' AND kind='spot'")
get "/training/$COURSE/exercises/$SPOT" | grep -q 'name="part_b"' && pass "exercice « repérez les indices » affiché" || fail "exercice spot"
r=$(curl -s -b "$JAR" "$BASE/training/$COURSE/exercises/$SPOT" -d part_a=on -d part_b=on)
echo "$r" | grep -q "Score : 0 %" && pass "une fausse alerte annule un indice trouvé" || fail "score fausse alerte"
r=$(curl -s -b "$JAR" "$BASE/training/$COURSE/exercises/$SPOT" -d part_b=on -d part_c=on -d part_d=on -d part_e=on -d part_f=on)
echo "$r" | grep -q "Parfait : 100 %" && pass "tous les indices trouvés : 100 %" || fail "score parfait"
echo "$r" | grep -q "Œil de lynx" && pass "badge « Œil de lynx » obtenu" || fail "badge œil de lynx"
TF=$($PSQL -tA -c "SELECT id FROM exercises WHERE course_id='$COURSE' AND kind='truefalse'")
curl -s -b "$JAR" "$BASE/training/$COURSE/exercises/$TF" -d tf_t1=vrai -d tf_t2=faux -d tf_t3=vrai | grep -q "Parfait : 100 %" && pass "vrai ou faux corrigé côté serveur" || fail "vrai ou faux"
SC=$($PSQL -tA -c "SELECT id FROM exercises WHERE course_id='00000000-0000-4000-8000-000000000106'")
r=$(curl -s -b "$JAR" "$BASE/training/00000000-0000-4000-8000-000000000106/exercises/$SC" -d path= -d choice=1)
echo "$r" | grep -q "jamais envoyé cet e-mail" && pass "mise en situation : embranchement suivi" || fail "scénario étape"
curl -s -b "$JAR" "$BASE/training/00000000-0000-4000-8000-000000000106/exercises/$SC" -d path=1 -d choice=0 | grep -q "Parfait : 100 %" && pass "mise en situation terminée et notée" || fail "scénario fin"
[ "$(curl -s -o /dev/null -w '%{http_code}' -b "$JAR" "$BASE/training/00000000-0000-4000-8000-000000000106/exercises/$SC" -d path=9 -d choice=9)" = 400 ] && pass "chemin de scénario invalide refusé" || fail "scénario invalide"
get / | grep -q "Grade : <strong>" && pass "grade affiché sur l'accueil" || fail "grade accueil"

echo "Simulation de phishing"
TPL=$($PSQL -tA -c "SELECT id FROM phishing_templates WHERE name='Expiration du mot de passe'")
r=$(post /phishing/new -d name=Test -d "template_id=$TPL" -d department=Finance)
CID=${r##*/}; [[ "$r" == 303* ]] && pass "brouillon créé (service Finance)" || fail "création campagne ($r)"
[ "$($PSQL -tA -c "SELECT count(*) FROM phishing_targets WHERE campaign_id='$CID'")" = 2 ] && pass "2 cibles, limitées au service" || fail "cibles"
r=$(post "/phishing/$CID/launch"); [[ "$r" == 303* ]] && pass "campagne lancée" || fail "lancement ($r)"
r=$(post "/phishing/$CID/launch"); [[ "$r" == 400* ]] && pass "double lancement refusé" || fail "double lancement ($r)"
T1=$($PSQL -tA -c "SELECT token FROM phishing_targets pt JOIN users u ON u.id=pt.user_id WHERE campaign_id='$CID' AND u.email='alice@exemple.fr'")
T2=$($PSQL -tA -c "SELECT token FROM phishing_targets pt JOIN users u ON u.id=pt.user_id WHERE campaign_id='$CID' AND u.email='bob@exemple.fr'")
[ "$(curl -s -o /dev/null -w '%{content_type}' "$BASE/t/o/$T1.gif")" = image/gif ] && pass "pixel d'ouverture" || fail "pixel"
page=$(curl -s "$BASE/t/c/$T1")
echo "$page" | grep -q "exercice de sensibilisation" && pass "page pédagogique après clic" || fail "landing"
echo "$page" | grep -qi "<form\|<input" && fail "la page pédagogique ne doit contenir aucun formulaire" || pass "aucun formulaire sur la page pédagogique"
curl -s "$BASE/t/r/$T2" | grep -q "Merci pour votre signalement" && pass "signalement enregistré" || fail "signalement"
[ "$(curl -s -o /dev/null -w '%{http_code}' "$BASE/t/c/deadbeef")" = 404 ] && pass "jeton invalide → 404" || fail "jeton invalide"
BOB=$($PSQL -tA -c "SELECT id FROM users WHERE email='bob@exemple.fr'")
[ "$($PSQL -tA -c "SELECT points FROM user_points WHERE user_id='$BOB' AND reason='signalement'")" = 150 ] && pass "signalement récompensé (+150)" || fail "points signalement"
[ "$($PSQL -tA -c "SELECT count(*) FROM user_points p JOIN users u ON u.id=p.user_id WHERE u.email='alice@exemple.fr'")" = 0 ] && pass "aucune pénalité pour un clic" || fail "pénalité clic"
get "/phishing/$CID" | grep -q "cliqué" && pass "résultats visibles dans la campagne" || fail "détail campagne"

echo "Tableau de bord"
get /dashboard | grep -q "Finance" && pass "indicateurs par service" || fail "dashboard"
get /dashboard/export.csv | head -1 | grep -q "score_risque" && pass "export CSV" || fail "export CSV"

echo "Marque blanche"
r=$(curl -s -b "$JAR" "$BASE/admin/branding" -d name=Acme -d primary_color=%23aa0000 -d accent_color=%23005500 -d logo_url= -d support_email=ssi@acme.fr)
echo "$r" | grep -q "Personnalisation enregistrée" && pass "personnalisation enregistrée" || fail "branding"
curl -s -b "$JAR" "$BASE/brand.css" | grep -q -- "--primary:#aa0000" && pass "couleurs servies par /brand.css" || fail "brand.css"
curl -s -b "$JAR" "$BASE/admin/branding" -d name=Acme -d primary_color=%23f2b800 -d accent_color=%23005500 | grep -q "trop claire" && pass "couleur sans contraste suffisant refusée" || fail "contraste"
get / | grep -q 'style=' && fail "aucun style en ligne attendu (CSP)" || pass "aucun style en ligne sur l'accueil"
curl -s -b "$JAR" "$BASE/admin/branding" -d name=Acme -d 'primary_color=red;}body{x' -d accent_color=%23005500 | grep -q "format #rrggbb" && pass "couleur invalide refusée" || fail "validation couleur"

echo "Logo hébergé"
printf '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#4B3FD1"/></svg>' > /tmp/vigie-logo.svg
curl -s -b "$JAR" -c "$JAR" "$BASE/admin/branding/logo" -F "logo=@/tmp/vigie-logo.svg;type=image/svg+xml" | grep -q "Logo enregistré" && pass "logo envoyé" || fail "envoi du logo"
L=$(get / | grep -o '/brand/logo?v=[0-9a-f]*' | head -1)
[ -n "$L" ] && pass "logo affiché dans l'en-tête" || fail "logo dans l'en-tête"
H=$(curl -sI "$BASE$L")
grep -qi "content-type: image/svg+xml" <<<"$H" && grep -qi "sandbox" <<<"$H" && pass "logo servi par Vigie, SVG en sandbox" || fail "service du logo"
curl -sI "$BASE/login" | grep -i "content-security-policy" | grep -q "img-src 'self';" && pass "CSP : images du seul domaine" || fail "CSP img-src"
printf '<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"></svg>' > /tmp/vigie-bad.svg
curl -s -b "$JAR" -c "$JAR" "$BASE/admin/branding/logo" -F "logo=@/tmp/vigie-bad.svg" | grep -q "gestionnaires" && pass "SVG avec script refusé" || fail "SVG dangereux accepté"
head -c 600000 /dev/urandom > /tmp/vigie-big.png
curl -s -b "$JAR" -c "$JAR" "$BASE/admin/branding/logo" -F "logo=@/tmp/vigie-big.png" | grep -q "512 Ko" && pass "fichier trop lourd refusé" || fail "taille du logo"

echo "Déconnexion / reconnexion avec MFA"
post /logout >/dev/null
r=$(post /login -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide); [[ "$r" == 303*"/login/mfa" ]] && pass "second facteur demandé" || fail "login ($r)"
[[ "$(curl -s -b "$JAR" -o /dev/null -w '%{redirect_url}' "$BASE/")" == *"/login/mfa" ]] && pass "accès bloqué avant le code" || fail "accès avant MFA"
next_step
r=$(post /login/mfa -d "code=$(totp "$SECRET")"); [[ "$r" == 303* ]] && pass "code accepté" || fail "code MFA ($r)"
get / | grep -q "Bonjour Admin" && pass "session ouverte" || fail "accueil"
r=$(curl -s "$BASE/login" -d email=admin@exemple.fr -d password=faux-mot-de-passe-xx); echo "$r" | grep -q "Identifiants incorrects" && pass "mauvais mot de passe refusé" || fail "mauvais mot de passe"

echo; echo "Tous les tests de fumée sont passés."
