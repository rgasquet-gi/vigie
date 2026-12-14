# Notifications Teams et Slack

Le satellite **Notifications** publie dans un canal Microsoft Teams ou Slack les événements choisis par chaque espace : votre équipe est prévenue là où elle travaille déjà.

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
    roles: [admin]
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

Seules les adresses Slack et Microsoft (Teams, Power Automate) sont acceptées : le satellite ne peut pas servir de relais vers votre réseau interne. L'adresse enregistrée n'est plus affichée. « Envoyer un message de test » vérifie la configuration ; si le canal ne répond pas, Vigie retente la livraison (1 min, 5 min, 30 min, 2 h, 12 h).
