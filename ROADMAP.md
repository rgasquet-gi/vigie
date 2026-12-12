# Feuille de route

Version actuelle : **0.1 (MVP)**. Les quatre modules du cahier des charges fonctionnent de bout en bout, avec le multi-tenant, la marque blanche, les revendeurs, la MFA et l'import CSV.

## v0.2 : prêt pour un premier client

- [ ] **Envoi SMTP** (`MAIL_MODE=smtp`, crate `lettre`) : expéditeur et serveur configurables par espace, envoi étalé dans le temps, file d'attente.
- [ ] **Invitations par e-mail** pour remplacer les mots de passe temporaires, réinitialisation de mot de passe.
- [ ] **Protection CSRF** par jeton (en complément des cookies `SameSite=Lax`).
- [ ] **Limitation du débit** sur la connexion et la vérification MFA.
- [ ] **QR code** d'enrôlement MFA, codes de secours.
- [ ] **Vérification DNS des domaines** (enregistrement TXT) avant activation.

## v0.3 : intégration en entreprise

- [ ] **SSO OIDC** (Entra ID, Google Workspace, Keycloak) : `users.external_id` et `password_hash` facultatif sont déjà prévus dans le schéma.
- [ ] **SSO SAML 2.0**.
- [ ] **Provisionnement SCIM 2.0** et synchronisation planifiée (LDAP / Entra ID).
- [ ] **Bouton « Signaler »** pour Outlook et Gmail, branché sur `/t/r/:token`.

## v0.4 : contenus et pilotage

- [ ] Éditeur de cours et de modèles de phishing dans l'interface, avec contenus propres à chaque espace.
- [ ] Parcours de formation assignés et relances automatiques.
- [ ] Vidéos et contenus multimédias, import SCORM.
- [ ] Rapports PDF pour la conformité (NIS 2, ISO 27001), historique et tendances.
- [ ] Planification de campagnes récurrentes et aléatoires.
- [ ] Internationalisation (anglais).

## Toujours hors périmètre

- Collecte d'identifiants ou de toute autre saisie sur les pages de simulation.
- Ciblage de personnes extérieures à l'organisation cliente.
