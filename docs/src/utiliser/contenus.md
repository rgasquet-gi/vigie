# Éditeur de contenus

**Administration → Contenus** permet d'adapter la formation et les simulations à votre organisation, sans toucher au catalogue commun de Vigie.

## Rédiger un module

**Nouveau module** ouvre l'éditeur :

- **titre**, **résumé** (affiché dans la liste) et **durée** ;
- **contenu**, rédigé en Markdown : `## Intertitre`, `**gras**`, `_italique_`, listes avec `-`, liens `[texte](https://…)`, encadrés avec `>` ;
- **quiz**, au format texte ci-dessous ;
- **Publier** le rend visible des collaborateurs ; sinon il reste en brouillon.

**Aperçu** montre le rendu sans enregistrer.

```text
? Que faire d'une clé USB trouvée sur le parking ?
- La brancher pour trouver son propriétaire
+ La remettre à l'équipe sécurité
- La formater avant de l'utiliser
> Une clé piégée peut infecter le poste dès son branchement.

? Vrai ou faux : une clé encore emballée est sans risque.
- Vrai
+ Faux
```

`?` ouvre une question, `+` marque la bonne réponse (une seule), `-` les autres (2 à 6 réponses en tout), `>` l'explication affichée après la réponse. Une ligne vide sépare deux questions. Comme pour le catalogue, 80 % de bonnes réponses valident le module.

Pour la sécurité de vos collaborateurs, le HTML saisi est affiché comme du texte, les images ne sont pas reprises et seuls les liens `https:`, `http:` et `mailto:` sont conservés.

## Adapter le catalogue

Les modules du catalogue Vigie sont communs à tous les espaces et ne se modifient pas. Pour chacun :

- **Dupliquer** crée une copie en brouillon dans votre espace, quiz compris. Le contenu d'origine, animations comprises, est conservé tant que vous ne saisissez pas de texte ;
- **Masquer** le retire de la formation de vos collaborateurs (et du calcul de leur progression) ; **Afficher** le rétablit.

Supprimer un module de votre espace efface la progression des collaborateurs sur ce module.

## Modèles de simulation

**Nouveau modèle** crée un e-mail de simulation propre à votre espace :

- **nom** (vu des administrateurs seulement), **objet** et **nom de l'expéditeur** affiché ; l'adresse d'expédition reste celle de l'instance ;
- **difficulté** et **module proposé** après un clic ;
- **message** en Markdown, avec deux variables : `{{name}}` (nom de la personne) et `{{link}}`, le lien de la simulation, **obligatoire** : `[Consulter le document]({{link}})`.

Un modèle ne peut contenir ni formulaire ni champ de saisie : Vigie ne recueille jamais d'identifiants. Un modèle déjà utilisé par une campagne est conservé pour l'historique. Les modèles du catalogue se dupliquent de la même façon que les modules.
