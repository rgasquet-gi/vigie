#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Éditeur de contenus : modules et modèles propres à un espace, catalogue,
# neutralisation du HTML et cloisonnement.
#
# Prérequis : instance où le test de fumée a tourné (MAIL_MODE indifférent).
# Usage : BASE=… PSQL=… scripts/content-test.sh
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
A="$TMP/admin"
a() { curl -s -b "$A" -c "$A" "$@"; }

echo "Connexion"
a -o /dev/null "$BASE/login" -d email=admin@exemple.fr -d password=une-phrase-de-passe-solide
LAST_STEP=$(( $(date +%s) / 30 )); next_step
a -o /dev/null "$BASE/login/mfa" -d "code=$(totp "$(sql "SELECT totp_secret FROM users WHERE email='admin@exemple.fr'")")"
check "page Contenus" 'a "$BASE/admin/content" | grep -q "Catalogue Vigie"'
# Collaboratrice : Chloé (responsable importée par le test de fumée) reçoit un mot de passe connu.
sql "UPDATE users SET password_hash = (SELECT password_hash FROM users WHERE email='admin@exemple.fr'), role='learner' WHERE email='bob@exemple.fr'" >/dev/null
L="$TMP/learner"; curl -s -o /dev/null -b "$L" -c "$L" "$BASE/login" -d email=bob@exemple.fr -d password=une-phrase-de-passe-solide
l() { curl -s -b "$L" -c "$L" "$@"; }

echo "Module propre à l'espace"
QUIZ=$'? Que faire d\'une clé USB trouvée ?\n- La brancher pour trouver son propriétaire\n+ La remettre à l\'équipe sécurité\n> Une clé piégée peut infecter le poste.\n\n? Vrai ou faux : une clé neuve est sans risque.\n- Vrai\n+ Faux'
MD=$'## Les clés USB\n\nUne **clé trouvée** est un piège classique.\n\n<script>alert(1)</script>\n\n[ANSSI](https://cyber.gouv.fr) [piège](javascript:alert(1))'
r=$(a -o /dev/null -w '%{redirect_url}' "$BASE/admin/content/courses/new" --data-urlencode "title=Clés USB trouvées" --data-urlencode "summary=Ne branchez jamais une clé inconnue." -d duration=5 -d published=on --data-urlencode "content_md=$MD" --data-urlencode "quiz=$QUIZ" -d action=save)
CID=$(grep -o '[0-9a-f-]\{36\}' <<<"$r")
check "module créé" '[ -n "$CID" ] && [ "$(sql "SELECT count(*) FROM quiz_questions WHERE course_id='"'"'$CID'"'"'")" = 2 ]'
check "module visible des collaborateurs" 'l "$BASE/training" | grep -q "Clés USB trouvées"'
PAGE=$(l "$BASE/training/$CID")
check "Markdown converti" 'grep -q "<strong>clé trouvée</strong>" <<<"$PAGE"'
check "HTML saisi neutralisé" '! grep -q "<script>alert" <<<"$PAGE" && grep -q "&lt;script&gt;" <<<"$PAGE"'
check "lien javascript: retiré, lien https conservé" '! grep -q "javascript:" <<<"$PAGE" && grep -q "href=\"https://cyber.gouv.fr\"" <<<"$PAGE"'
Q=( $(sql "SELECT id || ':' || correct_index FROM quiz_questions WHERE course_id='$CID' ORDER BY position") )
args=(); for q in "${Q[@]}"; do args+=(-d "q_${q%%:*}=${q##*:}"); done
check "quiz du module réussi" 'l "$BASE/training/$CID/quiz" "${args[@]}" | grep -q "module validé"'
check "publier sans question refusé" 'a "$BASE/admin/content/courses/$CID" -d "title=X" -d published=on -d "content_md=x" -d quiz= -d action=save | grep -q "au moins une question"'
check "quiz mal formé signalé avec sa ligne" 'a "$BASE/admin/content/courses/$CID" -d "title=X" -d "content_md=x" --data-urlencode "quiz=? Q
- a
- b" -d action=save | grep -q "indiquez la bonne réponse"'
check "aperçu sans enregistrer" 'a "$BASE/admin/content/courses/$CID" -d "title=Titre modifié" -d "content_md=Texte **aperçu**" --data-urlencode "quiz=$QUIZ" -d action=preview | grep -q "<strong>aperçu</strong>" && [ "$(sql "SELECT title FROM courses WHERE id='"'"'$CID'"'"'")" = "Clés USB trouvées" ]'

echo "Catalogue"
CAT=$(sql "SELECT id FROM courses WHERE tenant_id IS NULL ORDER BY position LIMIT 1")
CATTITLE=$(sql "SELECT title FROM courses WHERE id='$CAT'")
a -o /dev/null "$BASE/admin/content/courses/$CAT/visibility" -d hidden=1
check "module du catalogue masqué" '! l "$BASE/training" | grep -qF "$CATTITLE" && [ "$(curl -s -o /dev/null -w "%{http_code}" -b "$L" "$BASE/training/$CAT")" = 404 ]'
a -o /dev/null "$BASE/admin/content/courses/$CAT/visibility" -d hidden=0
check "module du catalogue réaffiché" 'l "$BASE/training" | grep -qF "$CATTITLE"'
check "le catalogue n'est jamais modifiable" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/admin/content/courses/$CAT")" = 404 ] && [ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/admin/content/courses/$CAT/delete" -X POST)" = 404 ]'
r=$(a -o /dev/null -w '%{redirect_url}' -X POST "$BASE/admin/content/courses/$CAT/duplicate")
DUP=$(grep -o '[0-9a-f-]\{36\}' <<<"$r")
check "duplication avec quiz, en brouillon" '[ "$(sql "SELECT published FROM courses WHERE id='"'"'$DUP'"'"'")" = f ] && [ "$(sql "SELECT count(*) FROM quiz_questions WHERE course_id='"'"'$DUP'"'"'")" = "$(sql "SELECT count(*) FROM quiz_questions WHERE course_id='"'"'$CAT'"'"'")" ]'
check "contenu du catalogue conservé (animations)" 'a "$BASE/admin/content/courses/$DUP" | grep -q "animations comprises"'

echo "Modèles de simulation"
check "lien {{link}} obligatoire" 'a "$BASE/admin/content/templates/new" -d name=Test -d subject=Objet -d sender_name=Service -d difficulty=facile --data-urlencode "body_md=Bonjour, sans lien" -d action=save | grep -q "doit contenir un lien"'
BODY=$'Bonjour {{name}},\n\nVotre badge expire demain.\n\n[Renouveler mon badge]({{link}})\n\n<form action="https://x"><input name="password"></form>'
r=$(a -o /dev/null -w '%{redirect_url}' "$BASE/admin/content/templates/new" -d "name=Badge expiré" -d "subject=Votre badge expire" -d "sender_name=Services généraux" -d difficulty=moyen -d "learning_course_id=$CID" --data-urlencode "body_md=$BODY" -d action=save)
TID=$(sql "SELECT id FROM phishing_templates WHERE name='Badge expiré'")
check "modèle enregistré" '[ -n "$TID" ] && [[ "$r" == *saved=1 ]]'
HTML=$(sql "SELECT body_html FROM phishing_templates WHERE id='$TID'")
check "aucun formulaire possible dans un modèle" '! grep -q "<form" <<<"$HTML" && ! grep -q "<input" <<<"$HTML"'
check "variable de lien conservée" 'grep -q "href=\"{{link}}\"" <<<"$HTML"'
check "aperçu avec valeurs d'exemple" 'a "$BASE/admin/content/templates/$TID" -d "name=Badge expiré" -d "subject=Votre badge expire" -d "sender_name=Services généraux" -d difficulty=moyen --data-urlencode "body_md=$BODY" -d action=preview | grep -q "Camille Martin"'
check "modèle proposé pour une campagne" 'a "$BASE/phishing/new" | grep -q "Badge expiré"'
loc=$(a -o /dev/null -w '%{redirect_url}' "$BASE/phishing/new" -d "name=Badges" -d "template_id=$TID" -d department=Finance)
check "campagne créée avec le modèle" '[[ "$loc" == */phishing/* ]]'
check "modèle utilisé : suppression refusée" 'a -X POST "$BASE/admin/content/templates/$TID/delete" | grep -q "conservé pour"'

echo "Cloisonnement"
OTHER=$(sql "INSERT INTO tenants (slug, name) VALUES ('autre-contenu', 'Autre') RETURNING id" | head -1)
OC=$(sql "INSERT INTO courses (tenant_id, title, summary, content_html) VALUES ('$OTHER', 'Secret', 's', 'x') RETURNING id" | head -1)
check "module d'un autre espace : 404 en édition et en lecture" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/admin/content/courses/$OC")" = 404 ] && [ "$(curl -s -o /dev/null -w "%{http_code}" -b "$L" "$BASE/training/$OC")" = 404 ]'
check "module d'un autre espace : suppression impossible" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" -X POST "$BASE/admin/content/courses/$OC/delete")" = 404 ] && [ "$(sql "SELECT count(*) FROM courses WHERE id='"'"'$OC'"'"'")" = 1 ]'
check "collaborateur : éditeur interdit (403)" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$L" "$BASE/admin/content")" = 403 ]'
sql "DELETE FROM tenants WHERE id='$OTHER'" >/dev/null

echo "Suppression"
check "module supprimé" 'a -X POST "$BASE/admin/content/courses/$DUP/delete" | grep -q "Module supprimé" && [ "$(sql "SELECT count(*) FROM courses WHERE id='"'"'$DUP'"'"'")" = 0 ]'
check "actions journalisées" '[ "$(sql "SELECT count(*) FROM audit_log WHERE action LIKE '"'"'content.%'"'"'")" -ge 6 ]'

[ "$FAILED" = 0 ] && echo && echo "Tous les tests de l'éditeur sont passés." || { echo; echo "Échec de tests de l'éditeur."; exit 1; }
