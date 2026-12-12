# Formation et quiz

## Le catalogue fourni

| Module | Durée | Exercices |
|---|---|---|
| Reconnaître un e-mail de phishing | 10 min | Repérez les indices, vrai ou faux |
| Des mots de passe solides et un gestionnaire | 8 min | Vrai ou faux |
| L'authentification multifacteur (MFA) | 7 min | Mise en situation |
| Sécurité au quotidien et en télétravail | 8 min | Vrai ou faux |
| Signaler un incident : vite et sans culpabilité | 5 min | Mise en situation |
| Ingénierie sociale et fraude au président | 8 min | Mise en situation |
| QR codes piégés et SMS frauduleux | 7 min | Repérez les indices |
| Deepfakes, IA et voix clonées | 7 min | Mise en situation |
| Protéger les données personnelles au quotidien | 6 min | Vrai ou faux |

Ces contenus sont en français, originaux et publiés sous licence Apache 2.0 : vous pouvez les réutiliser et les adapter. Plusieurs modules comportent une courte animation (hameçon, cadenas à deux clés, faux QR code…), qui s'arrête si l'utilisateur a demandé à réduire les animations sur son appareil.

## Les exercices

Chaque module propose des exercices pour s'entraîner avant le quiz :

- **Repérez les indices** : l'utilisateur clique sur les éléments suspects d'un faux e-mail ou d'un faux SMS. Chaque fausse alerte annule un indice trouvé : cocher tout ne rapporte rien. Chaque élément est ensuite expliqué.
- **Vrai ou faux** : des idées reçues à démêler, chacune avec son explication.
- **Mise en situation** : un scénario à embranchements, où chaque choix a des conséquences et un retour immédiat.

Les exercices fonctionnent sans JavaScript, et leur score est toujours calculé par le serveur.

## Le quiz

Chaque module se termine par un quiz. Après validation, chaque question affiche la bonne réponse et une explication.

- Il faut **80 %** de bonnes réponses pour valider un module.
- Le meilleur score est conservé, et le nombre de tentatives est suivi.
- Un module validé le reste, même si une tentative ultérieure est moins bonne.

## Lien avec les simulations

Chaque modèle de simulation de phishing est associé à un module. Une personne qui clique pendant un exercice est orientée vers ce module depuis la page pédagogique.

## Ajouter vos propres contenus

Pour l'instant, les cours propres à un espace s'ajoutent en base (table `courses` avec le `tenant_id` de l'espace, et table `quiz_questions`). Un éditeur dans l'interface est prévu.

## Points, grades et badges

La progression est récompensée, jamais sanctionnée :

| Action | Points |
|---|---|
| Valider un module | 100 |
| Réussir un quiz sans faute | 50 |
| Réussir un exercice (50 % ou plus), puis parfaitement | 15 + 15 |
| Signaler une simulation de phishing | 150 |
| Obtenir un badge | 25 |

Chaque récompense n'est attribuée qu'une fois. **Cliquer sur une simulation ne fait jamais perdre de points.**

Les grades suivent l'équipage d'un navire : **Mousse**, **Matelot** (150 points), **Gabier** (400), **Quartier-maître** (800), **Vigie** (1 300). Six badges, illustrés par des pavillons de signalisation, récompensent les étapes clés : Premier pas, Sans faute, Œil de lynx, Bon réflexe, Assidu et Équipage complet.

La page **Progression** affiche le grade, les badges, les dernières récompenses et le **défi des services** : un classement par moyenne de points par personne, **sans aucun nom**. Les services de moins de 3 personnes n'y figurent pas, pour qu'on ne puisse identifier personne.

