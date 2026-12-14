# Accessibilité

Vigie vise la conformité au **RGAA 4.1** (référentiel général d'amélioration de l'accessibilité), qui reprend les critères des WCAG 2.1 niveau AA.

## État

**Partiellement conforme** : aucune non-conformité détectée par les tests automatisés ; l'audit complet des 106 critères du RGAA par un auditeur indépendant reste à mener avant la version 1.0.

## Ce qui est vérifié à chaque modification

La CI exécute **axe-core** dans Chromium (`scripts/a11y-test.py`) sur 25 pages : pages publiques (connexion, mot de passe oublié, page d'explication d'une simulation), parcours du collaborateur (accueil, formation, module, progression, boîte à outils, double authentification) et administration (tableau de bord, campagnes, signalements, utilisateurs, personnalisation, contenus, SSO, intégrations, messagerie, données personnelles, espaces clients). Toute non-conformité WCAG 2.0, 2.1 et 2.2 (A, AA) fait échouer la CI.

## Choix de conception

- Langue de la page déclarée (`lang="fr"`), titre de page unique (« page · espace »).
- Lien d'évitement « Aller au contenu », repères de navigation, une seule zone principale.
- Focus toujours visible (contour de 3 px), navigation complète au clavier, y compris dans les exercices interactifs.
- Contrastes vérifiés, y compris pour les couleurs choisies par chaque espace : la personnalisation refuse une couleur qui ne contraste pas assez avec le blanc.
- Animations désactivées si l'utilisateur a demandé à réduire les mouvements (`prefers-reduced-motion`).
- Formulaires : étiquettes associées, erreurs annoncées (`role="alert"`), confirmations en `role="status"`.
- Vidéos : sous-titres WebVTT ; tableaux avec en-têtes de lignes et de colonnes.

## Limites connues

- Les contenus importés (paquets SCORM, vidéos, modules créés par un espace) relèvent de leurs auteurs.
- Le contenu servi par les modules satellites suit les mêmes classes que Vigie, mais n'est pas couvert par l'audit automatique.

## Signaler un problème

Ouvrez un ticket sur le dépôt, en précisant la page, le navigateur et l'aide technique utilisée (lecteur d'écran, agrandisseur, commande vocale).
