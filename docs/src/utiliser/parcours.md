# Parcours et formation juste à temps

## Assigner un module

**Administration → Parcours** assigne un module à tout l'espace ou à un service, avec une échéance (14 jours par défaut). Chaque personne reçoit un e-mail avec un lien direct vers le module, et le retrouve en tête de son accueil, rubrique **À suivre**. Les personnes qui ont déjà validé le module ne sont pas concernées.

L'affectation se termine dès que la personne réussit le quiz du module. Le tableau de suivi indique, pour chaque module, le nombre de personnes concernées, la part qui l'a validé et les retards. **Annuler** retire les affectations en cours d'un module ; celles qui sont terminées restent dans l'historique.

## Formation juste à temps

Associez un module à un modèle de simulation (champ **Module proposé après un clic**, voir [Éditeur de contenus](contenus.md)). Quand une personne clique sur le lien d'une simulation, ce module lui est **assigné aussitôt**, avec une échéance à 7 jours : la formation arrive au moment où elle est la plus utile. La page pédagogique l'y invite, et son accueil l'indique « proposé après un exercice de simulation ».

Un clic ne fait jamais perdre de points : il déclenche seulement de la formation.

## Relances

Une tâche de fond relance par e-mail les personnes qui n'ont pas terminé un module assigné : une première fois 48 heures après l'affectation, puis toutes les 72 heures, trois relances au plus. Avec plusieurs réplicas, un verrou PostgreSQL garantit qu'une seule instance envoie les relances.

| Variable | Défaut | Rôle |
|---|---|---|
| `REMINDER_AFTER_HOURS` | `48` | Délai avant la première relance |
| `REMINDER_EVERY_HOURS` | `72` | Intervalle entre deux relances |
| `JOBS_INTERVAL_SECONDS` | `900` | Fréquence de passage de la tâche de fond |
