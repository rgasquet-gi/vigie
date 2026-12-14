# Langues

Vigie existe en **français**, **anglais**, **espagnol** et **allemand** : espace des collaborateurs (connexion, double authentification, accueil, formation, exercices, boîte à outils, progression, certificat, pages d'exercice de simulation, e-mails) comme administration (utilisateurs, contenus, simulations, tableau de bord, intégrations, revendeurs).

## Langue de l'espace

Dans **Administration → Personnalisation**, le champ *Langue de l'interface* fixe la langue par défaut :

| Réglage | Effet |
|---|---|
| Français (par défaut), English, Español, Deutsch | tout l'espace s'affiche dans cette langue |
| Langue du navigateur | chacun voit la langue de son navigateur si elle est proposée, sinon le français |

## Choix de chacun

Le pied de page propose un sélecteur de langue. Le choix est retenu un an sur le navigateur et, pour une personne connectée, dans son compte : ses e-mails partent alors dans cette langue. Sans choix personnel, les e-mails suivent la langue de l'espace.

Les pages d'exercice de simulation n'affichent pas le sélecteur (elles ne contiennent aucun formulaire), mais suivent la langue de l'espace ou celle déjà choisie.

## Ce qui reste en français

- les **contenus de formation** (modules, quiz, exercices, modèles de simulation) : ils s'affichent dans la langue où ils ont été rédigés. Un espace peut rédiger ses propres modules dans sa langue (voir [Contenus](contenus.md)) ;
- le rapport de conformité PDF ;
- les pages des modules satellites.

## Contribuer à une traduction

Les textes sont dans `locales/<langue>.json` : une clé, un texte. Le français fait référence ; une clé absente d'une langue est un échec de la compilation des tests (`cargo test`), de même qu'un paramètre `{nom}` oublié ou ajouté. Pour une nouvelle langue, ajoutez son fichier et son code dans `LOCALES` (`src/i18n.rs`).
