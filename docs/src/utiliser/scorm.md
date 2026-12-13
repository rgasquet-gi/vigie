# Modules SCORM

Le satellite **Modules SCORM** importe les paquets SCORM 1.2 et 2004 que votre organisation possède déjà : modules achetés à un éditeur, fournis par un organisme ou créés avec Articulate, Storyline ou iSpring. Les collaborateurs les suivent dans Vigie, peuvent reprendre où ils en étaient, et les modules terminés apparaissent dans leur progression.

## Pourquoi une origine à part

Un paquet SCORM exécute son propre JavaScript, écrit par un tiers. Servi sur le domaine de Vigie, il aurait accès aux sessions. Le satellite le sert donc sur un **domaine dédié** (par exemple `scorm.exemple.fr`), affiché dans un cadre :

- sur ce domaine, une page d'enveloppe fournit au paquet l'API SCORM et transmet ses résultats à Vigie par `postMessage`, vers la seule origine de l'espace ;
- les fichiers d'un paquet ne sont servis qu'avec un jeton de session personnel, valable 8 heures ;
- Vigie n'autorise ce domaine que dans les cadres de la page de lecture (`frame-src`) ;
- l'archive est vérifiée à l'import : `imsmanifest.xml` présent, aucun chemin sortant du paquet, taille et nombre de fichiers limités.

## Installer

Avec le chart Helm :

```yaml
extensions:
  - slug: scorm
    name: Modules SCORM
    menu: Modules SCORM
    frameOrigins: [https://scorm.exemple.fr]
    maxBodyMb: 200
    image:
      repository: rgasquet-gi/vigie-scorm
    port: 8000
    public:
      port: 8001
      host: scorm.exemple.fr
      tlsSecret: scorm-tls
    persistence:
      enabled: true
      size: 10Gi
```

Le chart expose le domaine du contenu avec l'Ingress (ou la Route OpenShift) de Vigie. Avec Docker, publiez le port 8001 sur ce domaine et passez `CONTENT_URL=https://scorm.exemple.fr`, `VIGIE_URL`, `VIGIE_EXTENSION_SECRET` et un volume sur `/data`. Côté Vigie, déclarez le satellite avec `"frame_origins": ["https://scorm.exemple.fr"]` et `"max_body_mb": 200`.

## Utiliser

- **Administrateurs** : *Modules SCORM → Importer un paquet SCORM* (archive ZIP). Un paquet peut être supprimé, avec ses tentatives.
- **Collaborateurs** : *Commencer* ou *Reprendre*. L'avancement est enregistré à chaque étape et toutes les 30 secondes.
- **Responsables** : *Suivi par service* (modules commencés et terminés).

Un module est terminé quand le paquet le déclare `passed` ou `completed` (SCORM 1.2), ou `completed` sans échec (SCORM 2004). Le score, ramené sur 100, est conservé.

## Formations externes dans Vigie

Le satellite déclare chaque module terminé par l'API (`POST /api/v1/external-completions`). Toute autre plateforme peut faire de même avec un jeton d'API en écriture :

```json
{"user_id": "…", "source": "lms-rh", "reference": "cours-42", "title": "RGPD au quotidien", "score": 92}
```

La formation apparaît dans la page **Progression** de la personne, sous « Autres formations suivies ».
