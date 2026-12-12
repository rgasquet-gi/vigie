# Politique de sécurité

## Signaler une vulnérabilité

Merci de **ne pas ouvrir d'issue publique**. Utilisez la fonction [« Report a vulnerability »](../../security/advisories/new) de GitHub (signalement privé). Indiquez la version concernée, les étapes de reproduction et l'impact estimé.

Nous accusons réception sous 5 jours ouvrés et visons un correctif sous 30 jours pour les failles critiques.

## Mesures en place

- Mots de passe hachés avec **Argon2id** ; vérification à temps constant y compris pour les comptes inexistants.
- **MFA TOTP**, obligatoire par défaut pour les rôles administrateur et responsable.
- Sessions : jeton aléatoire de 256 bits dans un cookie `HttpOnly`, `SameSite=Lax`, `Secure` en production ; seule l'empreinte SHA-256 est stockée.
- Isolation multi-tenant : chaque requête est rattachée à un espace par son domaine, et une session n'est valable que sur l'espace qui l'a émise.
- Gabarits avec échappement HTML automatique ; couleurs, domaines et URLs de logo validés.
- Export CSV protégé contre l'injection de formules.
- Journal d'audit des actions sensibles (connexions, MFA, utilisateurs, campagnes, marque, domaines).

Limites connues de la v0.1 (voir [ROADMAP.md](ROADMAP.md)) : pas encore de jeton CSRF dédié, ni de limitation du débit de connexion, ni de vérification DNS des domaines.
