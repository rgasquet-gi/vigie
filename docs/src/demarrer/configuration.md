# Configuration

Vigie se configure par variables d'environnement. Sous Docker, elles sont dans le fichier `.env`. Avec Helm, elles sont générées à partir des valeurs du chart (colonne de droite).

| Variable | Défaut | Rôle | Valeur Helm |
|---|---|---|---|
| `DATABASE_URL` | aucun (obligatoire) | URL de connexion PostgreSQL 14+ | `database.*` ou `postgresql.*` |
| `BIND_ADDR` | `0.0.0.0:8080` | Adresse d'écoute | fixée par le chart |
| `PUBLIC_BASE_URL` | `http://localhost:8080` | URL utilisée dans les e-mails quand un espace n'a pas de domaine dédié | `config.publicBaseUrl` (par défaut : premier hôte public) |
| `SECURE_COOKIES` | `false` | Cookies réservés à HTTPS. À activer en production | `config.secureCookies` (`true`) |
| `DEFAULT_TENANT_SLUG` | `default` | Identifiant de l'espace créé au premier démarrage | `config.defaultTenant.slug` |
| `DEFAULT_TENANT_NAME` | `Vigie` | Nom de cet espace | `config.defaultTenant.name` |
| `DEFAULT_TENANT_DOMAINS` | `localhost,127.0.0.1` | Domaines rattachés à cet espace | `config.defaultTenant.domains` + hôtes Ingress/Route |
| `DEFAULT_TENANT_IS_RESELLER` | `false` | Autorise cet espace à créer des espaces clients | `config.defaultTenant.isReseller` |
| `STRICT_TENANT_DOMAINS` | `false` | Un domaine inconnu renvoie 404 au lieu de l'espace par défaut | `config.strictTenantDomains` |
| `REQUIRE_MFA_FOR_PRIVILEGED` | `true` | Double authentification obligatoire pour administrateurs et responsables | `config.requireMfaForPrivileged` |
| `SESSION_TTL_HOURS` | `12` | Durée de vie d'une session | `config.sessionTtlHours` |
| `METRICS_ADDR` | vide | Adresse du serveur des métriques Prometheus (`0.0.0.0:9090`) ; vide : désactivé | `metrics.enabled`, `metrics.port` |
| `METRICS_TOKEN` | vide | Jeton exigé pour lire les métriques | `metrics.tokenSecret` |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | vide | Collecteur OpenTelemetry (OTLP/HTTP, `http://collecteur:4318`) ; vide : pas de traces. Les autres variables `OTEL_*` standard s'appliquent | `config.otelEndpoint` |
| `LOG_FORMAT` | `text` | `json` : une ligne JSON par événement | `config.logFormat` |
| `SECRETS_KEY` | vide | Clé de chiffrement des secrets en base (32 octets en base64 : `openssl rand -base64 32`). Vide : secrets en clair | générée et conservée par le chart, ou `config.secretsKey.existingSecret` |
| `SMTP_ALLOW_PRIVATE_NETWORKS` | `false` | Autorise un espace à utiliser un relais SMTP sur une adresse privée | `extraEnv` |
| `SECRETS_KEY_PREVIOUS` | vide | Ancienne clé, pendant une rotation | clé `SECRETS_KEY_PREVIOUS` du Secret existant |
| `BOOTSTRAP_TOKEN` | vide | Jeton exigé pour créer le premier administrateur de l'espace racine | `config.bootstrapTokenSecret` (nom d'un Secret) |
| `DOMAIN_VERIFICATION` | `dns` | `dns` : un domaine ajouté n'est actif qu'après vérification TXT ; `trust` : immédiatement | `config.domainVerification` |
| `TRUST_PROXY_HEADERS` | `false` | Lit l'adresse du client dans `X-Forwarded-For` (derrière un proxy de confiance) | `config.trustProxyHeaders` (`true`) |
| `MAIL_MODE` | `log` | `log` : e-mails journalisés, pas envoyés ; `smtp` : envoyés par `SMTP_URL` | `config.mailMode` |
| `SMTP_URL` | vide | Relais SMTP, par exemple `smtp://utilisateur:secret@relais:587` | `config.smtpUrlSecret` (nom d'un Secret, clé `SMTP_URL`) |
| `OIDC_ALLOW_PRIVATE_NETWORKS` | `false` | Autorise un fournisseur OIDC sur une adresse privée (voir [SSO](../utiliser/sso.md#fournisseur-sur-le-réseau-interne)) | `config.oidcAllowPrivateNetworks` |
| `ALLOW_EXTERNAL_LOGOS` | `false` | Autorise des logos hébergés sur d'autres sites (ajoute `https:` à la directive CSP `img-src`) | `config.allowExternalLogos` |
| `REMINDER_AFTER_HOURS`, `REMINDER_EVERY_HOURS` | `48`, `72` | Relances des modules assignés (voir [Parcours](../utiliser/parcours.md#relances)) | `config.reminders.afterHours`, `config.reminders.everyHours` |
| `DEFAULT_TIMEZONE` | `Europe/Paris` | Fuseau des dates de planification des campagnes | `config.timezone` |
| `JOBS_INTERVAL_SECONDS` | `60` | Fréquence de la tâche de fond (campagnes planifiées, envois étalés, relances, file d'envoi) | |
| `MAIL_RETRY_BASE_SECONDS` | `60` | Unité des délais de la file d'envoi : nouvelles tentatives après 1, 5, 30, 120 et 720 unités | |
| `SYSLOG_TARGET` | vide | Export syslog du journal d'audit : `udp://hôte:514` ou `tcp://hôte:601` | `config.syslogTarget` |
| `EXTENSIONS` | vide | Modules satellites déclarés, en JSON (voir [Modules satellites](../utiliser/satellites.md)) | `extensions` |
| `EXTENSION_SECRET_<SLUG>` | | Secret partagé avec chaque satellite (32 caractères au moins) | généré par le chart |
| `WEBHOOK_ALLOW_PRIVATE_NETWORKS` | `false` | Autorise les webhooks vers une adresse privée | `config.webhookAllowPrivateNetworks` |
| `MAIL_FROM` | `vigie@localhost` | Adresse d'expédition ; le nom affiché est celui de l'espace | `config.mailFrom` |
| `RUST_LOG` | `vigie=info,tower_http=info` | Niveau de journalisation | `config.logLevel` |

## Choisir le mode d'exploitation

**Un seul client (auto-hébergé)** : gardez les valeurs par défaut et ajoutez votre domaine à `DEFAULT_TENANT_DOMAINS`.

**Plusieurs clients (SaaS)** : activez `STRICT_TENANT_DOMAINS=true` pour qu'un domaine non déclaré ne tombe jamais sur un espace existant. Chaque client reçoit son domaine ou sous-domaine.

**Revendeur ou MSP** : activez `DEFAULT_TENANT_IS_RESELLER=true`, puis créez vos espaces clients depuis l'interface (voir [Espaces revendeurs](../utiliser/revendeurs.md)).

## Envoi des e-mails

Vigie envoie trois sortes d'e-mails : les **invitations** (activation d'un compte), les liens de **mot de passe oublié** et les **simulations de phishing**. Chaque e-mail part au nom de l'espace (« Acme <securite@exemple.fr> »), en HTML avec une version texte.

**Mode `log` (par défaut).** Rien ne part : les e-mails sont écrits dans les journaux, le corps complet au niveau `debug` (`RUST_LOG=vigie=debug`). Les liens d'invitation s'affichent alors à l'administrateur, qui les transmet lui-même. Ce mode convient à l'évaluation.

**Mode `smtp`.** Les e-mails partent par le relais décrit par `SMTP_URL` :

| Forme de `SMTP_URL` | Connexion |
|---|---|
| `smtp://utilisateur:secret@relais:587` | STARTTLS **exigé** (port 587 par défaut) |
| `smtps://utilisateur:secret@relais` | TLS implicite (port 465 par défaut) |
| `smtp://relais:587?tls=opportunistic` | STARTTLS si le relais le propose |
| `smtp://127.0.0.1:1025?tls=none` | En clair : **tests locaux uniquement** |

Encodez les caractères spéciaux du mot de passe (`@` devient `%40`). Le certificat du relais est vérifié. Sous Kubernetes, placez l'URL dans un Secret :

```bash
kubectl create secret generic vigie-smtp --from-literal=SMTP_URL='smtp://vigie%40exemple.fr:secret@smtp.exemple.fr:587'
helm upgrade vigie oci://ghcr.io/rgasquet-gi/charts/vigie --reuse-values \
  --set config.mailMode=smtp --set config.smtpUrlSecret=vigie-smtp --set config.mailFrom=securite@exemple.fr
```

Pour les simulations, autorisez l'adresse d'expédition dans votre passerelle de messagerie (liste blanche) : sinon le filtrage anti-spam faussera les résultats.
