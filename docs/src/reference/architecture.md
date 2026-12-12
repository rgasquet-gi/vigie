# Architecture

Vigie est une application web monolithique en Rust, rendue côté serveur, adossée à PostgreSQL.

```text
navigateur ──HTTPS──▶ reverse proxy / Ingress ──HTTP──▶ vigie (Axum) ──▶ PostgreSQL
```

## Pile technique

| Composant | Choix |
|---|---|
| Serveur HTTP | Axum 0.7 sur Tokio |
| Base de données | PostgreSQL 14+, via tokio-postgres et deadpool |
| Gabarits | Askama (compilés et vérifiés à la compilation) |
| Cryptographie | Argon2 (mots de passe), totp-rs (MFA), SHA-256 (sessions) |
| Interface | HTML rendu serveur, CSS sans framework, un peu de JavaScript pour les outils |

## Organisation du code

```text
src/
  main.rs            routeur
  config.rs          variables d'environnement
  db.rs              pool, migrations, journal d'audit
  tenant.rs          résolution de l'espace par domaine, marque blanche
  auth/              mots de passe, MFA, sessions, contrôle d'accès
  modules/
    training.rs      cours, quiz, progression
    phishing.rs      campagnes, suivi, page pédagogique
    toolkit.rs       ressources et outils
    dashboard.rs     indicateurs, score de risque, export
    admin.rs         utilisateurs, import CSV, marque, domaines, revendeurs
migrations/          schéma et catalogue de départ, embarqués dans le binaire
templates/           gabarits HTML
static/              CSS et JavaScript
charts/vigie/        chart Helm
```

## Multi-tenant

Un intergiciel lit l'en-tête `Host`, retrouve l'espace dans `tenant_domains` et l'attache à la requête. Toutes les données métier portent un `tenant_id`. Les contenus de catalogue ont un `tenant_id` nul : ils sont partagés en lecture.

## Migrations

Les fichiers de `migrations/` sont embarqués dans le binaire et appliqués au démarrage, chacun dans une transaction, dans l'ordre. La table `schema_migrations` garde la trace de ceux qui sont appliqués, et un verrou consultatif PostgreSQL empêche deux instances de migrer en même temps.
