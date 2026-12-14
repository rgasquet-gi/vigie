# Audit de sécurité de décembre 2026

Ce rapport présente le test d'intrusion mené sur Vigie avant sa première version publique, les failles trouvées et leurs correctifs. Il est publié par transparence : Vigie est un outil de sécurité, ses utilisateurs doivent pouvoir juger de sa robustesse.

## Périmètre et méthode

- **Cible** : application web (version de développement précédant la 0.1.0), PostgreSQL 16, mode revendeur activé.
- **Approche** : boîte grise. Revue du code source, puis attaques réelles contre une instance de test, avec un compte administrateur, un compte collaborateur et un espace client.
- **Domaines testés** : authentification et sessions, double authentification, isolation entre espaces, contrôle d'accès par rôle, accès direct aux objets (IDOR), injections (SQL, HTML, formules tableur), requêtes intersites, en-têtes de sécurité, gestion des domaines, traversée de chemin, déni de service applicatif.
- **Rejouabilité** : chaque attaque est automatisée dans `scripts/security-test.sh`, exécuté à chaque pull request (job `securite`).

## Synthèse

| Réf. | Faille | Gravité | État |
|---|---|---|---|
| V1 | Prise de contrôle d'un espace client nouvellement créé | Critique | Corrigée |
| V2 | Force brute sur le mot de passe | Élevée | Corrigée |
| V3 | Force brute sur le code de double authentification | Élevée | Corrigée |
| V4 | Détournement d'un domaine non vérifié | Élevée | Corrigée |
| V5 | Requêtes intersites (CSRF), y compris depuis un sous-domaine | Moyenne | Corrigée |
| V6 | Absence d'en-têtes de sécurité (clickjacking, CSP) | Moyenne | Corrigée |
| V7 | Rejeu d'un code de double authentification | Faible | Corrigée |
| V8 | Fuite du jeton de suivi des simulations par l'en-tête Referer | Faible | Corrigée |
| V9 | Session non renouvelée après la double authentification | Faible | Corrigée |

## Détail des failles

### V1 · Prise de contrôle d'un espace client (critique)

**Constat.** Quand un revendeur créait un espace client, celui-ci restait sans utilisateur. Or la page `/register` permet au premier visiteur d'un espace vide d'en devenir administrateur. Toute personne connaissant le domaine du client pouvait donc s'approprier son espace avant lui.

**Correctif.** Seul l'espace racine d'une instance accepte une inscription libre, et seulement tant qu'il est vide. Le revendeur crée l'administrateur du client en même temps que l'espace ; le mot de passe temporaire lui est affiché une seule fois. Une variable `BOOTSTRAP_TOKEN` permet en outre d'exiger un jeton pour la création du tout premier compte d'une instance.

### V2 · Force brute sur le mot de passe (élevée)

**Constat.** Le nombre d'essais de connexion n'était pas limité.

**Correctif.** Après 10 échecs en 15 minutes sur un même compte, ou 50 depuis une même adresse, les essais sont refusés (HTTP 429) et l'événement est journalisé. Le compteur est stocké en base, donc partagé entre réplicas. Un mot de passe de plus de 1 024 octets n'est pas haché, pour éviter d'épuiser le processeur.

### V3 · Force brute sur la double authentification (élevée)

**Constat.** Un attaquant connaissant le mot de passe pouvait essayer les codes à 6 chiffres sans limite. Avec une tolérance de ±30 secondes, une attaque de quelques heures avait de bonnes chances d'aboutir.

**Correctif.** Après 5 codes invalides en 15 minutes, la session en attente est révoquée, l'utilisateur doit recommencer la connexion et l'événement `auth.mfa_locked` est journalisé.

### V4 · Détournement d'un domaine (élevée)

**Constat.** Un administrateur pouvait rattacher à son espace n'importe quel domaine encore libre, et ce domaine était aussitôt routé vers lui. Si l'adresse publique de l'instance n'était pas explicitement déclarée, il pouvait la capter, et tous les utilisateurs arrivant par cette adresse voyaient son espace : un scénario idéal d'hameçonnage.

**Correctif.** Un domaine ajouté reste inactif tant que son propriétaire n'a pas publié l'enregistrement DNS `_vigie-challenge.<domaine>` avec le jeton fourni. Un espace ne peut vérifier que ses propres domaines, et un revendeur ceux de ses clients. Le mode `DOMAIN_VERIFICATION=trust` désactive cette étape pour un opérateur unique.

### V5 · Requêtes intersites (moyenne)

**Constat.** Seul l'attribut `SameSite=Lax` du cookie protégeait les formulaires. Il ne bloque pas les requêtes venant d'un sous-domaine du même site, cas typique d'une instance qui héberge ses clients en sous-domaines.

**Correctif.** Toute requête d'écriture dont l'en-tête `Sec-Fetch-Site` n'est ni `same-origin` ni `none`, ou dont l'`Origin` ne correspond pas à l'hôte, est refusée (HTTP 403). En HTTPS, le cookie de session porte le préfixe `__Host-`, qu'un sous-domaine ne peut ni lire ni écraser.

### V6 · En-têtes de sécurité (moyenne)

**Constat.** Aucun en-tête de sécurité n'était envoyé : l'application pouvait notamment être affichée dans un cadre par un site tiers (clickjacking).

**Correctif.** Chaque réponse porte une politique CSP stricte (`default-src 'none'`, scripts et styles du seul domaine, sans `unsafe-inline` ; l'interface ne contient plus aucun style ni script en ligne), ainsi que `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: same-origin`, `Permissions-Policy`, `Cross-Origin-Opener-Policy` et, en HTTPS, `Strict-Transport-Security`.

### V7 · Rejeu d'un code de double authentification (faible)

**Constat.** Un même code restait valable pendant toute sa fenêtre de validité : un code intercepté pouvait être réutilisé.

**Correctif.** Le pas de temps du dernier code accepté est mémorisé ; un code de même pas ou d'un pas antérieur est refusé.

### V8 · Fuite du jeton de suivi (faible)

**Constat.** La page affichée après un clic sur une simulation transmettait son adresse, et donc le jeton de suivi, aux sites ouverts ensuite.

**Correctif.** `Referrer-Policy: same-origin` sur toutes les réponses : aucun Referer n'est transmis à un autre site.

Une première version utilisait `no-referrer`. Le test dans un vrai navigateur a montré que cette valeur conduit les navigateurs à envoyer `Origin: null` sur les formulaires, que la protection V5 refuse : tous les formulaires étaient bloqués. Les tests en ligne de commande ne pouvaient pas le voir. La CI exécute désormais aussi un test dans Chromium.

### V9 · Session non renouvelée (faible)

**Constat.** Le jeton de session délivré après le mot de passe restait le même une fois la double authentification validée.

**Correctif.** Une nouvelle session est créée à la validation du code, et l'ancienne est supprimée.

## Contrôles conformes

Ces attaques ont été tentées sans succès, et sont rejouées à chaque pull request :

- injection SQL dans les formulaires et les identifiants d'URL ;
- XSS stockée par les noms, services et champs d'import ;
- accès d'un collaborateur aux pages d'administration et aux indicateurs ;
- consultation ou lancement d'une campagne d'un autre espace (IDOR) ;
- réutilisation d'une session sur un autre espace ;
- traversée de chemin sur les fichiers statiques ;
- corps de requête de plus de 2 Mo ;
- injection de formules dans l'export CSV ;
- maintien de la session d'un compte désactivé.

## Contrôles automatisés en continu

| Job de CI | Ce qu'il vérifie |
|---|---|
| `securite` | Les attaques de cet audit et les contrôles conformes (`scripts/security-test.sh`) |
| `ci` | Parcours dans un vrai navigateur (Chromium) : connexion, double authentification, formulaires, absence d'erreur et de violation CSP (`scripts/browser-test.py`) |
| `deps` | Vulnérabilités connues (base RustSec) et licences des dépendances, avec cargo-deny |
| `docker` | Vulnérabilités critiques et élevées corrigibles de l'image, avec Trivy (bloquant) |
| `dast` | Scan dynamique OWASP ZAP (baseline), rapport joint à chaque exécution |

## Scan dynamique OWASP ZAP

Le scan « baseline » de ZAP, lancé contre l'application corrigée, donne **63 contrôles réussis, aucun échec et 5 avertissements** :

| Alerte | Analyse | Décision |
|---|---|---|
| Contenu non mis en cache (10049) | Informatif, souhaitable sur des pages authentifiées | Acceptée |
| Requête d'authentification identifiée (10111) | Informatif | Acceptée |
| Absence de jeton anti-CSRF (10202) | La protection repose sur `Sec-Fetch-Site` et `Origin`, défense recommandée par l'OWASP que ZAP ne détecte pas ; elle est vérifiée par les tests d'attaque | Acceptée |
| Joker dans la CSP (10055) | `img-src https:` permet les logos hébergés ailleurs | Acceptée jusqu'à l'hébergement des logos dans Vigie |
| En-tête COEP absent (90004) | — | Corrigée : `Cross-Origin-Embedder-Policy: credentialless` |

## Analyse de l'image (Trivy)

Le premier scan de l'image a relevé **16 vulnérabilités de gravité élevée**, toutes dans les paquets de l'image de base Debian (glibc, zlib, zstd, PAM, util-linux) et non dans Vigie. Plutôt que de seulement mettre ces paquets à jour, l'image a été reconstruite autour d'un **binaire statique** (musl) dans une image **distroless/static** : ni glibc, ni OpenSSL, ni shell, ni gestionnaire de paquets. Une première étape vers l'image distroless « cc » ramenait le compte à 2 (glibc et OpenSSL, pas encore reconstruites par Google) ; le binaire statique supprime ces deux bibliothèques. Une sous-commande `vigie healthcheck` remplace les sondes qui utilisaient un shell. Le scan est exécuté à chaque pull request et bloque toute vulnérabilité critique ou élevée corrigible.

## Risques résiduels

- **Adresse du logo** (corrigé depuis) : les logos sont hébergés par Vigie et la politique CSP se limite à `img-src 'self'`. `ALLOW_EXTERNAL_LOGOS=true` rétablit l'ancien comportement pour qui en a besoin.
- **Invitations** (depuis la 0.2) : un lien d'activation à usage unique, valable 7 jours, remplace les mots de passe temporaires. Seule son empreinte est stockée. En `MAIL_MODE=log`, le lien s'affiche à l'administrateur, qui pourrait l'utiliser à la place de la personne : réservez ce mode à l'évaluation.
- **Durée de session** : 12 heures par défaut, sans expiration sur inactivité. La durée est réglable avec `SESSION_TTL_HOURS`.
- **Jetons d'API, SSO, SCIM** : absents de cette version, ils feront l'objet d'un audit à leur arrivée.

## Deuxième passe (14 décembre 2026)

Périmètre : fonctionnalités ajoutées depuis la première passe :

- modules satellites et leur passerelle, satellites SMS, SCORM, notifications et LDAP ;
- bouton « Signaler », passkeys, chiffrement des secrets, relais SMTP par espace ;
- RGPD, revendeurs (sièges, bibliothèque), groupes SCIM, métriques.

Méthode : revue de code, tests d'attaque automatisés (`scripts/security-test.sh`, section « Fonctionnalités récentes »), analyse des dépendances (`cargo deny`, Trivy).

### Constats

| N° | Gravité | Constat | État |
|---|---|---|---|
| A2-1 | Élevée | La passerelle `/m/<slug>/` relayait les requêtes d'un responsable ou d'un administrateur sans second facteur, alors que le cœur l'exige. | Corrigé : la passerelle applique la même règle que le cœur. |
| A2-2 | Moyenne | Dépendance `crypto-bigint` 0.5 (RUSTSEC-2026-0387, opérations à temps non constant), via `p256` 0.13. La vérification WebAuthn ne manipule que des données publiques. | Corrigé : `p256` 0.14 (`crypto-bigint` 0.7.12). |
| A2-3 | Faible | La signature d'un satellite (`Extension slug:horodatage:hmac`) ne porte pas de nonce : interceptée sur le réseau interne, elle reste rejouable pendant sa fenêtre de 5 minutes. | **Corrigé** : la signature porte un nonce à usage unique (`Extension slug:horodatage:nonce:hmac`), mémorisé dix minutes ; une signature rejouée est refusée. |
| A2-4 | Info | Le contenu SCORM s'exécute avec `unsafe-inline` et `unsafe-eval`, comme l'exigent la plupart des paquets. | Par conception : il est servi sur une origine dédiée, sans cookie ni accès à Vigie, derrière un jeton de session personnel. |
| A2-5 | Info | Les pages en fragment d'un satellite sont insérées sans filtrage dans la mise en page de Vigie. | Par conception : un satellite est un service de confiance, déclaré par l'opérateur (documenté). |

### Contrôles ajoutés (S1 à S9)

- **S1 — Cloisonnement entre espaces** : export, effacement, réinitialisation MFA et suivi des signalements d'un autre espace.
- **S2 — Force brute** sur la clé du bouton « Signaler » : 429.
- **S3 — Relais SMTP d'un espace** vers l'adresse de métadonnées du cloud ou la boucle locale : refusé.
- **S4 — Signature de satellite forgée** (SCIM, API) et passerelle sans satellite déclaré.
- **S5 — Passkeys** : ajout sans TOTP, connexion sans session en attente.
- **S6 et S7 — Réglages réservés** : RGPD pour les administrateurs, sièges pour le revendeur.
- **S8 — Métriques** absentes du port de l'application.
- **S9 — Page du complément Outlook** : clé requise, et elle seule peut être affichée en cadre.

Ces contrôles s'ajoutent aux tests de bout en bout de chaque fonctionnalité, par exemple :

- remontée de dossier et redirections confinées dans la passerelle ;
- isolation de l'origine SCORM ;
- adresses de notification limitées à Slack et Microsoft ;
- défi WebAuthn à usage unique et vérification de l'utilisateur.

Un **audit de sécurité externe** reste prévu avant la version 1.0.
