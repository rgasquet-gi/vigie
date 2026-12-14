# Sécurité

## Signaler une vulnérabilité

N'ouvrez pas d'issue publique : utilisez le [signalement privé de GitHub](https://github.com/rgasquet-gi/vigie/security/advisories/new). La politique complète est dans [SECURITY.md](https://github.com/rgasquet-gi/vigie/blob/main/SECURITY.md).

## Mesures en place

### Authentification et sessions

- Mots de passe hachés avec **Argon2id**, 12 caractères minimum. La vérification prend le même temps qu'un compte existe ou non, pour ne pas révéler les adresses inscrites.
- Comptes activés par **invitation** : lien de 256 bits à usage unique (7 jours ; 1 heure pour un mot de passe oublié), dont seule l'empreinte SHA-256 est stockée. Son utilisation révoque les autres liens du compte et ferme ses sessions. La demande de mot de passe oublié répond de la même façon pour toute adresse et se limite à 3 par quart d'heure.
- **SSO OpenID Connect** : PKCE (S256), `state` lié au navigateur par un cookie et à usage unique, `nonce`, signature, émetteur, audience et expiration du jeton vérifiés. Émetteur en HTTPS sur une adresse publique (protection SSRF), redirections non suivies. Adresse non vérifiée ou hors des domaines autorisés refusée.
- **SSO SAML 2.0** (satellite) : signature vérifiée avec le seul certificat déclaré et lecture du seul contenu signé, assertion unique et non chiffrée exigée, émetteur, audience, destinataire, dates, `InResponseTo` et rejeu contrôlés, entités XML externes désactivées. Le pont de connexion du cœur n'accepte qu'un jeton signé du satellite, lié à l'espace, valable une minute et à usage unique.
- **SCIM 2.0** : jeton porteur de 256 bits par espace (empreinte seule en base), tentatives limitées par adresse, cloisonnement par espace ; l'annuaire ne peut ni attribuer de rôle privilégié ni désactiver le dernier administrateur.
- **Contenus rédigés par les espaces** : Markdown converti par Vigie, HTML saisi affiché comme du texte, images retirées, liens limités à `https:`, `http:` et `mailto:` ; aucun formulaire possible dans un modèle de simulation.
- **Médias** : vidéos et sous-titres reconnus par leur contenu, servis aux seules personnes connectées de l'espace ; politique CSP `media-src 'self'`.
- **API et webhooks** : jetons de 256 bits (empreinte seule), lecture ou écriture, échecs limités par adresse ; webhooks signés HMAC-SHA256 avec horodatage, appels sortants en HTTPS vers des adresses publiques, sans suivre les redirections.
- E-mails envoyés en **TLS** : STARTTLS exigé par défaut, certificat du relais vérifié, en-têtes nettoyés des retours à la ligne.
- **Double authentification TOTP** (RFC 6238), obligatoire par défaut pour les administrateurs et les responsables.
- Session : jeton aléatoire de 256 bits dans un cookie `HttpOnly`, `SameSite=Lax`, `Secure` en production. Seule son empreinte SHA-256 est stockée en base.
- Une session n'est valable que sur l'espace qui l'a émise. Désactiver un compte supprime ses sessions.

### Isolation des espaces

Chaque requête est rattachée à un espace par son domaine, et chaque requête métier filtre sur cet espace. Avec `STRICT_TENANT_DOMAINS=true`, un domaine inconnu ne mène à aucun espace.

### Application

- Gabarits compilés avec échappement HTML automatique.
- Couleurs, domaines et identifiants validés côté serveur. Logos hébergés par Vigie, reconnus par leur contenu ; SVG avec script, gestionnaires d'événements ou références externes refusés, et servis avec une CSP `sandbox`.
- Export CSV protégé contre l'injection de formules.
- Jetons de suivi des simulations de 244 bits d'aléa.
- Journal d'audit des actions sensibles.

### Conteneurs et Kubernetes

- Binaire **statique** (musl) dans une image **distroless/static** : ni glibc, ni OpenSSL, ni shell, ni gestionnaire de paquets. Utilisateur non root (UID 10001, groupe 0), compatible avec un UID arbitraire.
- Chart conforme au profil Pod Security **restricted** et à la SCC OpenShift **restricted-v2** : aucune capacité Linux, système de fichiers en lecture seule, seccomp `RuntimeDefault`, aucun jeton de compte de service monté.
- Images signées (cosign), avec SBOM et attestation de provenance.

## Protections ajoutées après l'audit

- Limitation des tentatives : 10 échecs de mot de passe par compte, 50 par adresse et 5 codes MFA en 15 minutes.
- Codes de double authentification à usage unique, et nouvelle session après leur validation.
- Secrets chiffrés en base (XChaCha20-Poly1305, données associées liées à la colonne) : graines TOTP, secret client OIDC, clés des webhooks ; rotation de clé sans interruption.
- Passkeys (WebAuthn) vérifiées côté serveur : défi à usage unique de 5 minutes, origine et domaine (rpId) contrôlés, présence et vérification de l'utilisateur exigées, ES256 ou RS256 (2048 bits au moins), compteur de signatures croissant contre le clonage.
- Dix codes de secours par compte (59 bits d'entropie chacun), stockés sous forme d'empreinte liée au compte, à usage unique ; leur utilisation, leur régénération et la réinitialisation par un administrateur sont journalisées.
- Refus des requêtes d'écriture intersites (en-têtes `Sec-Fetch-Site` et `Origin`), cookie `__Host-` en HTTPS.
- Politique CSP stricte, sans style ni script en ligne, et en-têtes de sécurité sur toutes les réponses ; aucun Referer transmis à un autre site.
- Domaines actifs seulement après vérification DNS ; espaces clients créés avec leur administrateur.

Le détail des failles trouvées et corrigées est dans le [rapport d'audit](audit.md).
