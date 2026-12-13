#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Vidéos et sous-titres : envoi, insertion dans un module, diffusion par plages.
# Prérequis : instance où le test de fumée a tourné.
# Usage : BASE=… PSQL=… scripts/media-test.sh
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
sql "UPDATE users SET password_hash='$HASH', role='learner', is_active=TRUE WHERE email='bob@exemple.fr'" >/dev/null
L="$TMP/l"; curl -s -o /dev/null -b "$L" -c "$L" "$BASE/login" -d email=bob@exemple.fr -d password=une-phrase-de-passe-solide

echo "Envoi"
# En-tête MP4 (« ftyp ») suivi de données : suffisant pour la détection et la diffusion.
{ printf '\0\0\0\x18ftypmp42\0\0\0\0mp42isom'; head -c 300000 /dev/urandom; } > "$TMP/v.mp4"
printf 'WEBVTT\n\n00:00.000 --> 00:02.000\nBonjour\n' > "$TMP/s.vtt"
check "vidéo envoyée" 'a "$BASE/admin/content/media/upload" -F "file=@$TMP/v.mp4" -F "name=Faux support" | grep -q "« Faux support » enregistré"'
check "sous-titres envoyés" 'a "$BASE/admin/content/media/upload" -F "file=@$TMP/s.vtt" | grep -q "enregistré"'
printf '<svg onload=alert(1)></svg>' > "$TMP/x.svg"
check "format non reconnu refusé" 'a "$BASE/admin/content/media/upload" -F "file=@$TMP/x.svg" | grep -q "Format non reconnu"'
head -c 70000000 /dev/zero > "$TMP/big.mp4"
check "fichier de plus de 64 Mo refusé" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$A" "$BASE/admin/content/media/upload" -F "file=@$TMP/big.mp4")" != 200 ] && [ "$(sql "SELECT count(*) FROM media")" = 2 ]'
VID=$(sql "SELECT id FROM media WHERE kind='video'"); SUB=$(sql "SELECT id FROM media WHERE kind='captions'")

echo "Insertion dans un module"
QUIZ=$'? Question\n+ Oui\n- Non'
r=$(a -o /dev/null -w '%{redirect_url}' "$BASE/admin/content/courses/new" -d "title=Le faux support" -d published=on --data-urlencode "content_md=Regardez :
::video $VID $SUB" --data-urlencode "quiz=$QUIZ" -d action=save)
CID=$(grep -o '[0-9a-f-]\{36\}' <<<"$r")
check "module avec vidéo enregistré" '[ -n "$CID" ]'
PAGE=$(curl -s -b "$L" "$BASE/training/$CID")
check "lecteur vidéo et sous-titres dans la page" 'grep -q "<video controls preload=\"metadata\" src=\"/media/$VID\">" <<<"$PAGE" && grep -q "<track kind=\"captions\" src=\"/media/$SUB\"" <<<"$PAGE"'
check "vidéo d'un autre espace ou inconnue refusée" 'a "$BASE/admin/content/courses/new" -d title=X --data-urlencode "content_md=::video 00000000-0000-4000-8000-000000000000" -d action=save | grep -q "vidéo inconnue"'
check "CSP : médias du seul domaine" 'curl -sI "$BASE/login" | grep -i content-security-policy | grep -q "media-src '"'"'self'"'"'"'

echo "Diffusion"
SIZE=$(stat -c %s "$TMP/v.mp4")
H=$(curl -s -D - -o "$TMP/full" -b "$L" "$BASE/media/$VID")
check "fichier complet servi" 'grep -q "200" <<<"$(head -1 <<<"$H")" && cmp -s "$TMP/full" "$TMP/v.mp4"'
H=$(curl -s -D - -o "$TMP/part" -b "$L" -H "Range: bytes=100-199" "$BASE/media/$VID")
check "plage servie (206, Content-Range)" 'grep -q " 206" <<<"$(head -1 <<<"$H")" && grep -qi "content-range: bytes 100-199/$SIZE" <<<"$H" && [ "$(stat -c %s "$TMP/part")" = 100 ] && cmp -s "$TMP/part" <(tail -c +101 "$TMP/v.mp4" | head -c 100)'
check "plage hors du fichier : 416" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$L" -H "Range: bytes=99999999-" "$BASE/media/$VID")" = 416 ]'
check "sans connexion : redirection vers la connexion" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/media/$VID")" = 303 ]'
OTHER=$(sql "INSERT INTO tenants (slug, name) VALUES ('autre-media', 'Autre') RETURNING id" | head -1)
OM=$(sql "INSERT INTO media (tenant_id, kind, name, content_type, size, sha256, data) VALUES ('$OTHER', 'video', 'x', 'video/mp4', 1, 'aaaaaaaaaaaaaaaaaaaa', '\\x00') RETURNING id" | head -1)
check "média d'un autre espace : 404" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$L" "$BASE/media/$OM")" = 404 ]'
sql "DELETE FROM tenants WHERE id='$OTHER'" >/dev/null
check "collaborateur : gestion des médias interdite (403)" '[ "$(curl -s -o /dev/null -w "%{http_code}" -b "$L" "$BASE/admin/content/media")" = 403 ]'
check "média supprimé" 'a -X POST "$BASE/admin/content/media/$SUB/delete" | grep -q "Média supprimé"'

[ "$FAILED" = 0 ] && echo && echo "Tous les tests des médias sont passés." || { echo; echo "Échec de tests des médias."; exit 1; }
