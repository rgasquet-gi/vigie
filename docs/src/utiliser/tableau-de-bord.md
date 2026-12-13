# Tableau de bord RSSI

Le tableau de bord est accessible aux responsables et aux administrateurs. Il présente les indicateurs de l'espace, au total et par service.

| Indicateur | Définition |
|---|---|
| Formation complétée | Part moyenne des modules validés par collaborateur |
| Score moyen aux quiz | Moyenne des meilleurs scores obtenus |
| Taux de clic | Clics rapportés aux simulations envoyées |
| Taux de signalement | Signalements rapportés aux simulations envoyées |
| Score de risque | Synthèse de 0 (faible) à 100 (élevé), détaillée ci-dessous |

## Score de risque

Pour chaque service :

```text
  45 % × taux de clic
+ 30 % × (1 − formation complétée)
+ 15 % × (1 − score moyen aux quiz)
+ 10 % × (1 − taux de signalement)
```

Tant qu'aucune simulation n'a été envoyée à un service, les deux termes liés au phishing sont ignorés et les deux autres sont pondérés à proportion. Le niveau est **faible** jusqu'à 33, **modéré** jusqu'à 66, **élevé** au-delà.

## Export

**Exporter en CSV** produit un fichier avec une ligne par service et une ligne de total, séparateur `;`, directement exploitable dans un tableur ou un rapport de conformité. Les valeurs sont protégées contre l'injection de formules.

## Rapport de conformité (PDF)

**Rapport de conformité (PDF)** produit, pour la période choisie (3 à 24 mois), une pièce justificative à remettre à un auditeur ou à la direction :

- synthèse : effectif, complétion, score moyen, personnes à jour, simulations, taux de clic et de signalement, double authentification des comptes privilégiés ;
- détail par service et niveau de risque ;
- évolution mois par mois ;
- campagnes de simulation de la période ;
- parcours assignés et retards ;
- correspondance avec **NIS 2** (article 21, § 2, g et article 20, § 2) et **ISO/IEC 27001:2022** (clauses 7.2 et 7.3, mesure 6.3 de l'annexe A).

Le rapport est réservé aux responsables et administrateurs. Son empreinte SHA-256 est enregistrée dans le journal d'audit de l'espace (action `report.generated`) et renvoyée dans l'en-tête HTTP `X-Report-SHA256` : un auditeur peut ainsi vérifier qu'un exemplaire n'a pas été modifié (`sha256sum rapport.pdf`). Les dates du rapport sont en temps universel (UTC).
