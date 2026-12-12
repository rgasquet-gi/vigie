# Essai rapide avec Docker

Il vous faut Docker et Docker Compose.

```bash
git clone https://github.com/rgasquet-gi/vigie.git
cd vigie
cp .env.example .env
docker compose up -d
```

Ouvrez <http://localhost:8080>.

1. Cet espace n'a encore aucun compte : cliquez sur **Créer le compte administrateur**.
2. Choisissez un mot de passe d'au moins 12 caractères.
3. Vous arrivez sur l'enrôlement de la double authentification : ajoutez le compte dans votre application d'authentification (Microsoft Authenticator, Google Authenticator, FreeOTP, Bitwarden…) et saisissez le code affiché.

La double authentification est obligatoire pour les administrateurs : les pages d'administration restent inaccessibles tant qu'elle n'est pas activée.

## Utiliser l'image publiée

Plutôt que de construire l'image localement, vous pouvez utiliser celle du registre GitHub. Dans `docker-compose.yml`, remplacez `build: .` par :

```yaml
    image: ghcr.io/rgasquet-gi/vigie:latest
```

Pour la production, épinglez une version précise (par exemple `ghcr.io/rgasquet-gi/vigie:0.1.0`) et lisez [Mise en production](production.md).

## Arrêter et nettoyer

```bash
docker compose down        # arrête les services, conserve les données
docker compose down -v     # supprime aussi la base
```
