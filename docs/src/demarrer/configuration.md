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
| `BOOTSTRAP_TOKEN` | vide | Jeton exigé pour créer le premier administrateur de l'espace racine | `config.bootstrapTokenSecret` (nom d'un Secret) |
| `DOMAIN_VERIFICATION` | `dns` | `dns` : un domaine ajouté n'est actif qu'après vérification TXT ; `trust` : immédiatement | `config.domainVerification` |
| `TRUST_PROXY_HEADERS` | `false` | Lit l'adresse du client dans `X-Forwarded-For` (derrière un proxy de confiance) | `config.trustProxyHeaders` (`true`) |
| `MAIL_MODE` | `log` | `log` : les e-mails sont journalisés, pas envoyés | `config.mailMode` |
| `RUST_LOG` | `vigie=info,tower_http=info` | Niveau de journalisation | `config.logLevel` |

## Choisir le mode d'exploitation

**Un seul client (auto-hébergé)** : gardez les valeurs par défaut et ajoutez votre domaine à `DEFAULT_TENANT_DOMAINS`.

**Plusieurs clients (SaaS)** : activez `STRICT_TENANT_DOMAINS=true` pour qu'un domaine non déclaré ne tombe jamais sur un espace existant. Chaque client reçoit son domaine ou sous-domaine.

**Revendeur ou MSP** : activez `DEFAULT_TENANT_IS_RESELLER=true`, puis créez vos espaces clients depuis l'interface (voir [Espaces revendeurs](../utiliser/revendeurs.md)).

## Envoi des e-mails

Dans cette version, seul le mode `log` existe : les e-mails de simulation sont écrits dans les journaux du serveur, pas envoyés. Le corps complet, avec les liens de suivi, apparaît au niveau `debug` (`RUST_LOG=vigie=debug`), ce qui permet de tester une campagne de bout en bout. L'envoi SMTP est la priorité de la prochaine version.
