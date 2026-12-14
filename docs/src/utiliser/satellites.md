# Modules satellites

Un module satellite est un **service HTTP déployé à côté de Vigie**, écrit dans le langage de votre choix. Vigie s'occupe de l'authentification, de la marque blanche, des menus et des droits ; le satellite n'implémente que sa fonction (simulations par SMS, intégration à un outil interne…).

Le cœur ne change pas : on ajoute ou on retire un satellite par configuration.

## Déclarer un satellite

C'est l'**opérateur** de l'instance qui déclare les satellites, dans la variable `EXTENSIONS` (JSON), avec un secret partagé par satellite dans `EXTENSION_SECRET_<SLUG>` (32 caractères au moins ; tirets remplacés par `_`) :

```bash
EXTENSIONS='[{"slug": "sms", "name": "Simulations SMS", "url": "http://vigie-sms:8000",
              "menu": "SMS", "roles": ["admin", "manager"], "events": ["simulation.clicked"]}]'
EXTENSION_SECRET_SMS=…
```

| Champ | Rôle |
|---|---|
| `slug` | Identifiant : minuscules, chiffres et tirets, 32 caractères au plus. Le satellite répond sous `/m/<slug>/`. |
| `name` | Nom affiché dans l'administration. |
| `url` | Adresse interne du service (non exposée). |
| `menu` | Libellé de l'entrée de menu (facultatif : pas d'entrée sans lui). |
| `roles` | Rôles autorisés parmi `admin`, `manager`, `learner` (tous par défaut). |
| `menu_roles` | Rôles qui voient l'entrée de menu, parmi `roles` (par défaut : `roles`). Utile quand toutes les personnes ouvrent des pages du satellite mais que seul l'administrateur le règle. |
| `events` | Événements à recevoir (tous si la liste est vide ou absente). |
| `frame_origins` | Origines que les pages du satellite peuvent afficher dans un cadre (contenu isolé, comme SCORM). |
| `max_body_mb` | Taille maximale d'un envoi relayé, en Mo (2 par défaut, 1024 au plus). |
| `login_label` | Fait du satellite un fournisseur de connexion : texte du bouton ajouté à la page de connexion (voir ci-dessous). |

Une déclaration invalide empêche le démarrage, avec un message explicite.

Avec le chart Helm, la valeur `extensions` déploie chaque satellite (Deployment, Service et Secret partagé généré puis conservé) et renseigne ces variables :

```yaml
extensions:
  - slug: sms
    name: Simulations SMS
    menu: SMS
    roles: [admin, manager]
    image:
      repository: rgasquet-gi/vigie-sms
    port: 8000
```

Le conteneur du satellite reçoit `VIGIE_URL` (adresse interne de Vigie), `VIGIE_EXTENSION_SLUG` et `VIGIE_EXTENSION_SECRET`. Pour un service déjà déployé ailleurs, indiquez `url` au lieu d'`image`.

## Activer par espace

Un satellite déclaré apparaît dans **Administration → Personnalisation → Modules**, sous le code `ext:<slug>`, et dans l'**offre** que fixe un revendeur pour ses clients. Désactivé, il disparaît des menus, sa passerelle répond « introuvable », il ne reçoit plus d'événements et ses appels à l'API sont refusés.

## Contrat d'un satellite

### Passerelle

Vigie relaie `/m/<slug>/<chemin>` vers `<url>/<chemin>`, avec la méthode, la requête et le corps d'origine :

- la personne doit être **connectée** et avoir un **rôle autorisé** (sinon renvoi vers la connexion, ou 403) ; comme dans le reste de Vigie, un responsable ou un administrateur doit avoir activé sa double authentification ;
- le chemin `/m/<slug>/public/…` est relayé **sans identité** et sans connexion (liens de suivi, pages publiques) ; il accepte aussi les envois venus d'une autre origine (retour d'un fournisseur d'identité) ;
- les **cookies** et l'en-tête `Authorization` ne sont jamais transmis ; seuls passent `Accept`, `Accept-Language`, `Content-Type`, `If-None-Match`, `If-Modified-Since`, `Range` et `User-Agent` ;
- Vigie ajoute `X-Vigie-Tenant` (identifiant de l'espace), `X-Vigie-Base-Url` (adresse publique de l'espace, pour construire des liens), `X-Vigie-Extension` et `X-Forwarded-Prefix: /m/<slug>` ;
- la réponse ne peut pas poser de cookie ; une redirection hors de `/m/<slug>/` est ramenée à sa racine (sauf pour les [fournisseurs de connexion](#fournisseurs-de-connexion)) ; les segments `..` sont refusés ; délai de 20 secondes et 20 Mo au plus.

Les formulaires sont protégés comme le reste de l'application (contrôle d'origine). Le satellite partage l'origine de Vigie : déclarez uniquement des services de confiance, maintenus comme le cœur.

### Identité signée

Pour une personne connectée, l'en-tête `X-Vigie-Identity` vaut `<charge utile>.<signature>` :

- la charge utile est un JSON encodé en base64url (sans remplissage) :

  ```json
  {"ext": "sms", "iat": 1765630800, "exp": 1765630860,
   "tenant": {"id": "…", "slug": "acme", "name": "Acme"},
   "user": {"id": "…", "email": "alice@acme.fr", "name": "Alice Martin",
            "role": "manager", "department": "Finance"}}
  ```

- la signature est `HMAC-SHA256(secret, <charge utile>)` en hexadécimal.

Le satellite **vérifie la signature** (comparaison en temps constant) et **refuse un jeton expiré** (`exp`, 60 secondes). Il ne doit jamais faire confiance à un en-tête non signé.

### Mise en page

Une réponse HTML portant `X-Vigie-Layout: fragment` est insérée dans la mise en page de l'espace (en-tête, menu, couleurs, pied de page) ; `X-Vigie-Title` donne le titre de la page. Le satellite n'a donc rien à faire pour la marque blanche. Il peut s'appuyer sur les classes de la feuille de style de Vigie (`panel`, `btn`, `form`, `table`…). La politique de sécurité du contenu s'applique : pas de script en ligne ; servez vos scripts et images sous `/m/<slug>/`.

Toute autre réponse (JSON, fichier, page complète) est renvoyée telle quelle.

### Événements

Les événements auxquels le satellite est abonné lui sont livrés en `POST <url>/vigie/events`, au format des [webhooks](integrations.md#webhooks) : corps `{id, type, tenant, created_at, data}` et en-tête `X-Vigie-Signature: t=<horodatage>,v1=<HMAC-SHA256(secret, "<t>.<corps>")>`. Seuls les espaces où le satellite est actif produisent des livraisons. Un satellite qui conserve des données personnelles doit traiter `user.erased` (voir [Données personnelles](donnees-personnelles.md)). Une réponse autre que 2xx déclenche de nouvelles tentatives (1 min, 5 min, 30 min, 2 h, 12 h).

### Accès à l'API

Le satellite appelle l'[API REST](integrations.md#api-rest) d'un espace avec :

```
Authorization: Extension <slug>:<horodatage>:<nonce>:<HMAC-SHA256(secret, "<slug>:<espace>:<horodatage>:<nonce>")>
```

où `<espace>` est l'identifiant de l'espace (`tenant.slug` de l'identité, ou `tenant` d'un événement), `<horodatage>` le temps Unix en secondes (±5 minutes) et `<nonce>` une valeur aléatoire de 16 à 64 caractères (lettres, chiffres, `-`, `_`), différente à chaque requête : une signature déjà présentée est refusée. La requête doit viser le domaine de l'espace (en-tête `Host`). L'accès vaut lecture et écriture, uniquement dans les espaces où le satellite est actif.

## Exemple minimal (Python)

```python
import base64, hashlib, hmac, json, os, time

SECRET = os.environ["VIGIE_EXTENSION_SECRET"].encode()

def identity(header):
    body, _, mac = (header or "").rpartition(".")
    expected = hmac.new(SECRET, body.encode(), hashlib.sha256).hexdigest()
    if not body or not hmac.compare_digest(expected, mac):
        return None
    data = json.loads(base64.urlsafe_b64decode(body + "=" * (-len(body) % 4)))
    return data if data["exp"] >= time.time() else None
```

## Fournisseurs de connexion

Un satellite déclaré avec `login_label` peut ouvrir une session, comme le satellite [Connexion SAML](saml.md) :

1. le bouton de la page de connexion mène à `/m/<slug>/public/login` ;
2. le satellite peut rediriger le navigateur vers une adresse `https://` (le fournisseur d'identité), ce qui est refusé aux autres satellites ;
3. une fois l'identité vérifiée, il redirige vers `/sso/bridge/<slug>?t=<charge>.<signature>`, où `<charge>` est un JSON en base64url signé (HMAC-SHA256, en hexadécimal) avec le secret du satellite :

```json
{"ext": "saml", "tenant": "acme", "sub": "identifiant stable", "email": "nina@acme.fr",
 "name": "Nina Durand", "create": true, "domains": "acme.fr",
 "iat": 1765700000, "exp": 1765700060, "jti": "aléa unique"}
```

Vigie refuse un jeton d'un autre satellite ou d'un autre espace, valable plus de deux minutes, expiré ou déjà présenté. Le compte est retrouvé par `<slug>|<sub>`, sinon par l'adresse (dans les domaines autorisés), et créé si `create` le permet. La connexion est journalisée (`auth.sso_login`).

Le satellite factice des tests (`scripts/satellite-mock.py`) montre l'ensemble du contrat : page en fragment, chemin public, réception d'événements et appel de l'API.
