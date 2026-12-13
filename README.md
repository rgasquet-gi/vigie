<p align="center"><img src="site/assets/logo.svg" alt="" width="72"></p>

# Vigie

**Plateforme open source et en marque blanche de sensibilisation à la cybersécurité.**

Vigie aide les organisations à former leurs collaborateurs aux bons réflexes de sécurité et à mesurer leur vigilance. Elle est pensée pour être **revendue ou opérée sous votre propre marque** : ESN, MSP, intégrateurs, RSSI externalisés.

Écrite en Rust, elle tient dans un binaire unique accompagné d'une base PostgreSQL.

> Licence **Apache 2.0** : utilisation, modification et revente libres, y compris dans une offre commerciale propriétaire.

📖 **Documentation : <https://rgasquet-gi.github.io/vigie/>**

---

## Fonctionnalités

| Module | Contenu |
|---|---|
| **Auto-formation** | 9 modules courts en français avec animations : phishing, mots de passe, MFA, télétravail, signalement, fraude au président, QR codes et SMS, deepfakes, données personnelles. Quiz corrigés et expliqués. |
| **Exercices et gamification** | Exercices interactifs (repérer les indices, vrai ou faux, mises en situation), points, grades, badges et défi anonyme entre services. Aucune pénalité. |
| **Simulations de phishing** | Campagnes de sensibilisation interne : modèles, ciblage par service, suivi des ouvertures, clics et signalements, page pédagogique immédiate avec renvoi vers le module de formation adapté. |
| **Boîte à outils** | Guides, procédures imprimables, ressources externes (Cybermalveillance.gouv.fr, ANSSI), plus deux outils exécutés dans le navigateur : testeur de mot de passe et analyseur de lien. |
| **Tableau de bord RSSI** | Indicateurs par service (formation, quiz, clics, signalements), score de risque de 0 à 100, export CSV. |
| **Marque blanche** | Nom, logo, couleurs et e-mail de support par espace ; domaines personnalisés. |
| **Multi-tenant et revendeurs** | Un espace par client, résolu à partir du domaine. Un espace « revendeur » crée et gère les espaces de ses clients. |
| **Sécurité** | Argon2id, MFA TOTP (obligatoire pour les rôles privilégiés), sessions en base hachées, rôles (administrateur, responsable, collaborateur), journal d'audit. |
| **Annuaire** | Invitations par e-mail, import CSV, SSO OpenID Connect et provisionnement SCIM 2.0 par espace. SAML : voir la [feuille de route](ROADMAP.md). |

### Garde-fous des simulations de phishing

Vigie sert exclusivement à la **sensibilisation interne**. Ces garde-fous sont intégrés au code :

- les cibles sont **uniquement des utilisateurs actifs de l'espace** : impossible de saisir une adresse libre ;
- seuls les **administrateurs avec MFA** créent et lancent une campagne, et chaque action est tracée dans le **journal d'audit** ;
- la page vue après un clic **révèle immédiatement l'exercice** et propose une formation. Elle ne contient **aucun formulaire** et **ne collecte aucune saisie** ;
- les modèles fournis sont **génériques** et n'imitent aucune marque réelle.

Avant toute campagne, informez vos collaborateurs (charte informatique, CSE le cas échéant) qu'ils peuvent faire l'objet d'exercices de sensibilisation.

---

## Démarrage rapide (Docker)

```bash
git clone https://github.com/rgasquet-gi/vigie.git && cd vigie
cp .env.example .env          # changez au minimum POSTGRES_PASSWORD
docker compose up -d
```

Ouvrez <http://localhost:8080> : le premier visiteur crée le compte administrateur, puis active la double authentification.

En production, placez Vigie derrière un reverse proxy HTTPS (Caddy, Traefik, Nginx) et définissez `SECURE_COOKIES=true`.

## Kubernetes (Helm)

Le chart est publié en OCI sur le registre GitHub. Il est compatible avec Kubernetes, k3s, RKE2 et OpenShift (SCC `restricted-v2`).

```bash
# Évaluation (PostgreSQL embarqué, Ingress Traefik de k3s)
helm install vigie oci://ghcr.io/rgasquet-gi/charts/vigie -n vigie --create-namespace \
  --set ingress.enabled=true --set ingress.className=traefik \
  --set ingress.hosts[0].host=vigie.example.com

# OpenShift avec une base externe (URL complète dans le Secret pg-app, clé DATABASE_URL)
helm install vigie oci://ghcr.io/rgasquet-gi/charts/vigie -n vigie \
  --set route.enabled=true --set route.host=vigie.apps.example.com \
  --set postgresql.enabled=false --set database.existingSecret=pg-app
```

Toutes les options sont décrites dans [`charts/vigie/values.yaml`](charts/vigie/values.yaml). Les images multi-architectures (amd64, arm64) sont publiées sur `ghcr.io/rgasquet-gi/vigie`.

## Développement

Prérequis : Rust 1.80+ et PostgreSQL 14+.

```bash
cp .env.example .env               # ajustez DATABASE_URL
cargo run                          # migrations appliquées au démarrage
cargo test                         # tests unitaires
scripts/smoke-test.sh              # test de bout en bout sur une instance vierge
```

## Configuration

Toute la configuration passe par des variables d'environnement, documentées dans [`.env.example`](.env.example). Les principales :

| Variable | Rôle |
|---|---|
| `DATABASE_URL` | Connexion PostgreSQL |
| `DEFAULT_TENANT_*` | Espace créé au premier démarrage (nom, domaines, statut revendeur) |
| `STRICT_TENANT_DOMAINS` | Renvoie une 404 pour un domaine inconnu (recommandé en mode SaaS) |
| `REQUIRE_MFA_FOR_PRIVILEGED` | Rend la MFA obligatoire pour les administrateurs et responsables (activé par défaut) |
| `MAIL_MODE` | `log` : e-mails journalisés ; `smtp` : envoyés par `SMTP_URL`, au nom de l'espace (`MAIL_FROM`) |

## Modes de déploiement

- **Auto-hébergé mono-client** : un `docker compose up` suffit, l'espace par défaut est créé automatiquement.
- **SaaS multi-clients** : `STRICT_TENANT_DOMAINS=true`, un domaine (ou sous-domaine) par client.
- **Revendeur / MSP** : `DEFAULT_TENANT_IS_RESELLER=true`. Depuis *Administration → Espaces clients*, créez un espace par client. Il hérite de votre marque, puis son premier administrateur s'inscrit sur son domaine.

## Architecture

```
src/
  main.rs            routeur Axum
  tenant.rs          résolution du tenant par domaine, marque blanche
  auth/              mots de passe, MFA TOTP, sessions, contrôle d'accès
  modules/
    training.rs      cours, quiz, progression
    phishing.rs      campagnes, suivi, page pédagogique
    toolkit.rs       ressources et outils
    dashboard.rs     indicateurs, score de risque, export
    admin.rs         utilisateurs, import CSV, marque, domaines, revendeurs
migrations/          schéma SQL et catalogue de départ (embarqués dans le binaire)
templates/           gabarits Askama (compilés et vérifiés à la compilation)
static/              CSS et JavaScript des outils
```

Stack : Axum 0.7, Tokio, tokio-postgres et deadpool, Askama, Argon2, totp-rs.

## Contribuer

Les contributions sont bienvenues : voir [CONTRIBUTING.md](CONTRIBUTING.md) et la [feuille de route](ROADMAP.md). Pour signaler une vulnérabilité, suivez [SECURITY.md](SECURITY.md).

## Licence

Distribué sous licence [Apache 2.0](LICENSE). Voir aussi [NOTICE](NOTICE).
