# Formation et quiz

## Le catalogue fourni

| Module | Durée |
|---|---|
| Reconnaître un e-mail de phishing | 10 min |
| Des mots de passe solides et un gestionnaire | 8 min |
| L'authentification multifacteur (MFA) | 7 min |
| Sécurité au quotidien et en télétravail | 8 min |
| Signaler un incident : vite et sans culpabilité | 5 min |

Ces contenus sont en français, originaux et publiés sous licence Apache 2.0 : vous pouvez les réutiliser et les adapter.

## Le quiz

Chaque module se termine par un quiz. Après validation, chaque question affiche la bonne réponse et une explication.

- Il faut **80 %** de bonnes réponses pour valider un module.
- Le meilleur score est conservé, et le nombre de tentatives est suivi.
- Un module validé le reste, même si une tentative ultérieure est moins bonne.

## Lien avec les simulations

Chaque modèle de simulation de phishing est associé à un module. Une personne qui clique pendant un exercice est orientée vers ce module depuis la page pédagogique.

## Ajouter vos propres contenus

Pour l'instant, les cours propres à un espace s'ajoutent en base (table `courses` avec le `tenant_id` de l'espace, et table `quiz_questions`). Un éditeur dans l'interface est prévu.
