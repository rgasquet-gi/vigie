# Feuille de route

Version actuelle : **0.1 (MVP)**. Les quatre modules du cahier des charges fonctionnent de bout en bout, avec le multi-tenant, la marque blanche, les revendeurs, la MFA et l'import CSV.

## Fait avant la 0.1.0

- [x] Test d'intrusion et correctifs : limitation des tentatives, protection intersite, CSP, vérification DNS des domaines (voir le rapport d'audit).

## v0.2 : prêt pour un premier client

- [x] **Envoi SMTP** (`MAIL_MODE=smtp`, crate `lettre`, TLS exigé) : invitations, mot de passe oublié et simulations, au nom de l'espace.
- [x] **Invitations par e-mail** à la place des mots de passe temporaires, renvoi d'invitation, réinitialisation de mot de passe.
- [ ] Expéditeur et relais SMTP propres à chaque espace, envoi étalé dans le temps et file d'attente.
- [ ] **QR code** d'enrôlement MFA, codes de secours.

## v0.3 : intégration en entreprise

- [x] **SSO OIDC** par espace (Entra ID, Google Workspace, Okta, Keycloak) : PKCE, création des comptes à la première connexion, domaines autorisés.
- [ ] **SSO SAML 2.0** (en attendant : Keycloak en intermédiaire, voir la documentation SSO).
- [x] **Provisionnement SCIM 2.0** (utilisateurs) : création, mise à jour, désactivation, jetons par espace.
- [ ] Groupes SCIM et synchronisation LDAP planifiée.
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
