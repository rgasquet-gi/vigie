# Notifications Teams, Slack et Google Chat

Le satellite **Notifications** publie dans un canal Microsoft Teams, Slack ou Google Chat les événements choisis par chaque espace : votre équipe est prévenue là où elle travaille déjà.

| Événement | Message |
|---|---|
| Message suspect signalé | qui l'a signalé, lien vers **Signalements** |
| Simulation signalée | « bon réflexe » |
| Clic sur une simulation | jamais nominatif |
| Module validé, certificat délivré | progression de l'organisation |
| Campagne lancée | nom de la campagne |

## Installer

```yaml
extensions:
  - slug: notifications
    name: Notifications
    menu: Notifications
    menuRoles: [admin]          # menu réservé aux administrateurs ; tout le monde répond au micro-quiz
    events: [report.suspicious, simulation.reported, simulation.clicked, course.completed, certificate.issued, campaign.launched]
    image:
      repository: rgasquet-gi/vigie-notifications
    persistence:
      enabled: true
```

## Configurer un canal

Dans **Notifications** (administrateurs), choisissez l'outil, collez l'adresse du webhook et cochez les événements :

- **Teams** : dans le canal, *Workflows → Publier dans un canal lorsqu'une requête webhook est reçue* (ou un webhook entrant) ; Vigie envoie une carte adaptative.
- **Slack** : une application avec *Incoming Webhooks* ; l'adresse commence par `https://hooks.slack.com/`.
- **Google Chat** : dans l'espace, *Applications et intégrations → Webhooks* ; l'adresse commence par `https://chat.googleapis.com/v1/spaces/`. Le micro-quiz y arrive sous forme de carte, avec un bouton par réponse.

Seules les adresses Slack, Microsoft (Teams, Power Automate) et Google Chat sont acceptées : le satellite ne peut pas servir de relais vers votre réseau interne. L'adresse enregistrée n'est plus affichée. « Envoyer un message de test » vérifie la configuration ; si le canal ne répond pas, Vigie retente la livraison (1 min, 5 min, 30 min, 2 h, 12 h).

## Micro-quiz

Une question courte part chaque semaine dans le canal : « Un fournisseur annonce un changement de RIB, que faites-vous ? », avec un bouton (Teams) ou un lien (Slack) par réponse. Douze questions tournent, sur l'hameçonnage, les mots de passe, la double authentification, la fraude au virement, les QR codes ou le signalement.

Dans **Notifications → Micro-quiz**, choisissez le jour et l'heure (fuseau `QUIZ_TZ`, `Europe/Paris` par défaut), ou publiez une question tout de suite.

Chacun répond dans Vigie, connecté : le choix cliqué dans le canal est présélectionné, et la réponse n'est enregistrée qu'à la validation (les outils de discussion ouvrent parfois les liens pour en afficher l'aperçu). La correction s'affiche aussitôt, avec la part de bonnes réponses de l'organisation.

Les réponses sont **anonymes** : le satellite ne garde qu'une empreinte de la personne (pour éviter les doubles réponses), et l'administrateur ne voit que le nombre de réponses et le taux de bonnes réponses par question.

Les pages du micro-quiz doivent être ouvertes à tous les rôles : gardez `roles` par défaut (tous) et réservez le menu avec `menuRoles: [admin]`. Les réglages restent réservés aux administrateurs, quel que soit le rôle.
