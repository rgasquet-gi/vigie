# Contribuer à Vigie

Merci de votre intérêt ! Toute contribution est bienvenue : correctifs, contenus de formation, traductions, fonctionnalités de la [feuille de route](ROADMAP.md).

## Mise en place

```bash
cp .env.example .env     # pointez DATABASE_URL vers un PostgreSQL local
cargo run
```

## Avant d'ouvrir une pull request

```bash
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
scripts/smoke-test.sh    # sur une base vierge
```

La CI exécute les mêmes vérifications.

## Conventions

- **Migrations** : n'éditez jamais une migration publiée. Ajoutez un fichier `migrations/NNNN_description.sql` et déclarez-le dans `src/db.rs`.
- **Multi-tenant** : toute requête sur des données métier filtre par `tenant_id`. Les contenus de catalogue (`tenant_id IS NULL`) sont en lecture seule pour les espaces.
- **Simulations de phishing** : les garde-fous décrits dans le README (cibles internes uniquement, aucune collecte de saisie, page pédagogique) ne sont pas négociables. Les pull requests qui les affaiblissent seront refusées.
- **Contenus** : rédigez des contenus originaux. Les modèles de phishing restent génériques et n'imitent aucune marque réelle.
- Interface et contenus en français pour l'instant ; l'internationalisation est prévue.

## Licence des contributions

En contribuant, vous acceptez que votre contribution soit publiée sous licence Apache 2.0 (article 5 de la licence).
