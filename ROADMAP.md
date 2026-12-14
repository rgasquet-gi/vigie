# Feuille de route

Vigie avance par versions. Chaque élément livré est testé en CI (tests de fumée, de sécurité, de navigateur et d'intégration) et documenté.

## Livré

- [x] **0.1** : formation et quiz, simulations de phishing, boîte à outils, tableau de bord RSSI ; multi-tenant, marque blanche, revendeurs, MFA, import CSV ; test d'intrusion et correctifs.
- [x] **Envoi SMTP** (TLS exigé) : invitations, mot de passe oublié et simulations, au nom de l'espace.
- [x] **Invitations par e-mail** à la place des mots de passe temporaires ; renvoi ; réinitialisation de mot de passe.
- [x] **SSO OpenID Connect** par espace (Entra ID, Google Workspace, Okta, Keycloak) : PKCE, création à la première connexion, domaines autorisés.
- [x] **Provisionnement SCIM 2.0** des utilisateurs : création, mise à jour, désactivation, jetons par espace.
- [x] **Logos hébergés** par Vigie : la politique CSP n'autorise plus d'images d'autres sites.
- [x] **Parcours assignés** par module et par service, avec échéance, suivi et **relances** par e-mail (tâche de fond verrouillée).
- [x] **Formation juste à temps** : un clic sur une simulation assigne aussitôt le module associé au modèle.
- [x] **Rapport de conformité NIS 2 / ISO 27001** en PDF : synthèse, services, tendances, campagnes, parcours, correspondance avec les référentiels, empreinte au journal d'audit.
- [x] **Campagnes planifiées**, étalées dans le temps et récurrentes (avec rotation des modèles).
- [x] **Affiches QR** de sensibilisation (quishing) : affiche A4 en PDF, scans comptés de façon anonyme.
- [x] **Certificats** de fin de parcours vérifiables et **saisons** de défis.
- [x] **Vidéos et sous-titres** hébergés, insérés dans les modules, diffusés par plages.
- [x] **Éditeur de contenus** : modules (Markdown sûr, quiz au format texte) et modèles de simulation propres à chaque espace ; duplication et masquage du catalogue.

## Contenus et pilotage

- [x] **Simulations par SMS** (smishing), premier module satellite : Twilio ou Brevo, formation juste à temps au clic.

## Architecture modulaire : un cœur et des modules satellites

Le cœur reste un binaire unique avec PostgreSQL. Les fonctions optionnelles s'y ajoutent sans le modifier.

- [x] **Modules activables par espace** (formation, simulations, boîte à outils, tableau de bord) et **offre** fixée par le revendeur pour chaque client.
- [x] **Contrat d'extension** pour les modules externes, dans n'importe quel langage : déclaration (menus, rôles, événements), passerelle `/m/<module>` transmettant l'identité dans un jeton signé, événements par webhooks signés (file en base), accès à l'API par signature.
- [x] **Déploiement Helm** des modules satellites (valeur `extensions` : Deployment, Service et secret partagé).
- [x] **Import SCORM** (module satellite) : paquets 1.2 et 2004 servis sur un domaine dédié, isolé de l'application, résultats transmis par messages et déclarés comme formations externes.

## Intégrations

- [x] **API REST** avec jetons par espace, **événements**, **webhooks** signés (et Splunk HEC), export **syslog** vers un SIEM.
- [x] **Bouton « Signaler »** pour Outlook et Gmail (simulations reconnues, vrais messages suspects transmis à l'équipe de sécurité) et **délai moyen de signalement**.
- [x] **Notifications Teams, Slack et Google Chat** (module satellite) : signalements, simulations, formation, campagnes.
- [x] **Micro-quiz** hebdomadaire dans Teams, Slack ou Google Chat, réponses anonymes dans Vigie (sans application de bot à installer).
- [x] **SSO SAML 2.0** : satellite fournisseur de service (signxml) et pont de connexion signé du cœur.
- [x] Groupes SCIM, avec rôle et service associés par l'administrateur.
- [x] Synchronisation LDAP planifiée (satellite, pont LDAP → SCIM).
- [x] Expéditeur et relais SMTP propres à chaque espace (chiffré), nouvelles tentatives d'envoi des simulations.
- [x] **File d'envoi** des e-mails : nouvelles tentatives avec délai croissant, abandon journalisé, corps chiffré au repos.

## Revendeurs et MSP

- [x] **Tableau de bord consolidé** de tous les clients, avec un repère anonyme entre eux.
- [x] **Bibliothèque de modèles partagés** (modules, modèles de simulation) proposée aux espaces clients.
- [x] **Sièges** par espace client, garantis par la base, en plus de l'offre de modules.
- [x] **Licences par module** : comptes actifs ayant accès à chaque module, par client, avec export CSV pour la facturation.

## Sécurité et exploitation

- [x] QR code d'enrôlement TOTP, **codes de secours** et réinitialisation par un administrateur.
- [x] **Passkeys (WebAuthn)** comme second facteur résistant à l'hameçonnage (ES256, RS256, vérification de l'utilisateur, compteur anti-clonage).
- [x] **Chiffrement au repos** des secrets (graines TOTP, secret OIDC, clés des webhooks) avec une clé dédiée et sa rotation.
- [x] **Rétention et purge RGPD** paramétrables par espace, effacement définitif et export des données d'un compte.
- [x] **Métriques Prometheus** (port dédié, ServiceMonitor), journaux JSON, guide de sauvegarde et de restauration.
- [x] Traces OpenTelemetry (OTLP/HTTP).

## Version 1.0

- [x] **Traduction** de l'espace des collaborateurs en anglais, espagnol et allemand (interface, e-mails, pages publiques) : langue de l'espace, du navigateur ou choisie par chacun.
- [x] Traduction de l'administration (utilisateurs, contenus, simulations, tableau de bord, intégrations, revendeurs).
- [x] **Traduction du catalogue** fourni (modules, quiz, exercices, fiches, modèles de simulation) en anglais, espagnol et allemand ; simulations envoyées dans la langue de chaque personne.
- [x] **Accessibilité** : audit automatisé axe-core en CI (25 pages, WCAG 2.x A et AA), déclaration d'accessibilité.
- [ ] Audit RGAA complet (106 critères) par un auditeur indépendant.
- [ ] Audit de sécurité externe.
- [x] Nonce à usage unique dans la signature des satellites (risque A2-3 de l'audit interne).

## Toujours hors périmètre

- Collecte d'identifiants ou de toute autre saisie sur les pages de simulation.
- Ciblage de personnes extérieures à l'organisation cliente.
