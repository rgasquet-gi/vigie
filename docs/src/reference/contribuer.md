# Contribuer

Les contributions sont bienvenues : corrections, contenus de formation, traductions, fonctionnalités de la [feuille de route](https://github.com/rgasquet-gi/vigie/blob/main/ROADMAP.md).

## Environnement de développement

Prérequis : Rust stable et PostgreSQL 14+.

```bash
git clone https://github.com/rgasquet-gi/vigie.git && cd vigie
cp .env.example .env     # pointez DATABASE_URL vers votre base
cargo run
```

## Avant d'ouvrir une pull request

```bash
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
scripts/smoke-test.sh          # sur une base vierge
helm lint --strict charts/vigie
```

La CI exécute ces vérifications, construit l'image et installe le chart dans un cluster kind éphémère. Le contrôle `ci` doit passer pour fusionner sur `main`.

## Règles du projet

- **Commits conventionnels** : ils alimentent le changelog. `feat:`, `fix:`, `docs:`, `ci:`, `chore:`…
- **Migrations** : n'éditez jamais une migration publiée, ajoutez-en une.
- **Multi-tenant** : toute requête métier filtre par `tenant_id`.
- **Simulations** : les garde-fous décrits dans [Simulations de phishing](../utiliser/phishing.md) ne sont pas négociables.
- **Contenus** : originaux, sans imitation de marque réelle.

Le détail est dans [CONTRIBUTING.md](https://github.com/rgasquet-gi/vigie/blob/main/CONTRIBUTING.md).

## Modifier cette documentation

Elle est écrite en Markdown dans `docs/src/` et construite avec [mdBook](https://rust-lang.github.io/mdBook/) :

```bash
cargo install mdbook
mdbook serve docs --open
```

Chaque page a un lien de modification qui ouvre le fichier sur GitHub.
