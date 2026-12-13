# Intégrations : API, webhooks et SIEM

**Administration → Intégrations** relie Vigie à vos outils.

## API REST

Créez un **jeton** (lecture seule, ou lecture et écriture), puis appelez l'API de votre espace avec l'en-tête `Authorization: Bearer <jeton>`. Le jeton n'est affiché qu'une fois ; seule son empreinte est conservée.

| Méthode et chemin | Rôle |
|---|---|
| `GET /api/v1/me` | Espace et droits du jeton |
| `GET /api/v1/users?department=&limit=&offset=` | Comptes |
| `GET /api/v1/courses` | Modules visibles dans l'espace |
| `GET /api/v1/progress?user_id=` | Progression (meilleur score, validation) |
| `GET /api/v1/campaigns`, `GET /api/v1/campaigns/<id>` | Campagnes et résultats |
| `GET /api/v1/stats` | Indicateurs par service (comme le tableau de bord) |
| `GET /api/v1/events?after=<id>&type=` | Événements, par ordre croissant ; reprenez à `next_after` |
| `POST /api/v1/assignments` | Assigner un module (jeton d'écriture) |
| `POST /api/v1/external-completions` | Déclarer une formation suivie ailleurs (voir [Modules SCORM](scorm.md#formations-externes-dans-vigie)) |

```bash
curl -s -H "Authorization: Bearer $JETON" https://securite.acme.fr/api/v1/stats
curl -s -X POST -H "Authorization: Bearer $JETON" -H "Content-Type: application/json" \
  -d '{"course_id": "…", "department": "Finance", "days": 14}' \
  https://securite.acme.fr/api/v1/assignments
```

Une affectation faite par l'API n'envoie pas d'e-mail immédiat ; les relances habituelles s'appliquent.

## Événements

| Type | Quand |
|---|---|
| `user.created` | Compte créé (ajout, import, SSO, SCIM) |
| `user.deactivated` | Compte désactivé |
| `course.completed` | Module validé pour la première fois |
| `simulation.clicked`, `simulation.reported` | Premier clic, premier signalement d'une simulation |
| `campaign.launched` | Campagne lancée |
| `assignment.created` | Module assigné (administration, API ou après un clic) |
| `certificate.issued` | Certificat délivré |

## Webhooks

Déclarez une adresse HTTPS et, au besoin, les types d'événements voulus (aucun : tous). Deux formats :

- **Vigie** : `POST` d'un JSON `{"id", "type", "tenant", "created_at", "data"}`, avec les en-têtes `X-Vigie-Event`, `X-Vigie-Delivery` et `X-Vigie-Signature: t=<horodatage>,v1=<signature>`. La signature est le HMAC-SHA256, avec le secret du webhook, de `<horodatage>.<corps>`. Vérifiez-la, et refusez un horodatage de plus de 5 minutes :

  ```python
  import hashlib, hmac, time
  def verifier(secret: str, entete: str, corps: bytes) -> bool:
      t, v1 = entete.split(",")[0][2:], entete.split("v1=")[1]
      attendu = hmac.new(secret.encode(), t.encode() + b"." + corps, hashlib.sha256).hexdigest()
      return abs(time.time() - int(t)) < 300 and hmac.compare_digest(v1, attendu)
  ```

- **Splunk HTTP Event Collector** : indiquez l'adresse du collecteur (`https://splunk:8088/services/collector/event`) et son jeton ; les événements arrivent avec le `sourcetype` `vigie:event`.

Une livraison échouée est retentée après 1 min, 5 min, 30 min, 2 h et 12 h, six tentatives au plus. Le tableau des webhooks indique les livraisons réussies, en attente et abandonnées, avec la dernière erreur ; **Relancer** les reprend aussitôt, **Tester** envoie un événement `webhook.test`.

Pour protéger le réseau interne, Vigie n'appelle que des adresses publiques en HTTPS et ne suit pas les redirections. Pour un collecteur interne : `WEBHOOK_ALLOW_PRIVATE_NETWORKS=true`.

## Export syslog (opérateur)

Avec `SYSLOG_TARGET=udp://siem:514` (ou `tcp://siem:601`), l'instance envoie tout son **journal d'audit** (connexions, actions d'administration, événements) à votre SIEM au format syslog RFC 5424, facilité *security*, message JSON. La position atteinte est conservée en base : un redémarrage ne fait ni perte ni doublon.
