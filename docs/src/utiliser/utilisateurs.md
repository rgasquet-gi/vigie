# Utilisateurs et import CSV

La page **Administration → Utilisateurs** liste les comptes de l'espace, avec leur service, leur rôle et l'état de leur double authentification.

## Ajouter une personne

Renseignez son e-mail, son nom, son service et son rôle. Vigie lui envoie une **invitation** : un lien personnel, valable 7 jours, pour choisir son mot de passe. Personne d'autre ne le connaît, pas même l'administrateur.

Tant que le compte n'est pas activé, il apparaît comme **invité** dans la liste, avec un bouton **Renvoyer l'invitation** (le lien précédent cesse alors de fonctionner).

Si l'instance n'envoie pas d'e-mails (`MAIL_MODE=log`), les liens d'activation s'affichent à l'administrateur après l'ajout : transmettez-les par un canal sûr.

## Mot de passe oublié

Le lien **Mot de passe oublié ?** de la page de connexion envoie un lien valable une heure. La réponse est la même que l'adresse ait un compte ou non, et les demandes sont limitées à 3 par quart d'heure et par compte. Changer de mot de passe ferme toutes les sessions ouvertes.

Le **service** sert à cibler les campagnes et à ventiler le tableau de bord : utilisez les mêmes libellés que votre organigramme.

## Importer un fichier CSV

Collez le contenu du fichier dans le champ d'import. Une ligne par personne :

```
email;nom;service;role;telephone
alice.martin@exemple.fr;Alice Martin;Finance;learner;+33612345678
bruno.leroy@exemple.fr;Bruno Leroy;Commercial;learner
chloe.petit@exemple.fr;Chloé Petit;Ressources humaines;manager
```

- Le séparateur peut être `;` ou `,`. La ligne d'en-tête est facultative.
- Le rôle vaut `learner` (collaborateur, par défaut), `manager` (responsable) ou `admin`.
- Le téléphone (5ᵉ colonne, facultative) sert aux modules qui en ont besoin, comme les simulations par SMS. Il s'écrit au format international (`+33612345678` ; espaces, points et tirets sont acceptés). Une colonne vide conserve le numéro déjà connu.
- Une adresse déjà connue est **mise à jour** (nom, service, rôle) et réactivée si besoin ; son mot de passe ne change pas.
- Les lignes invalides sont signalées avec leur numéro ; les autres sont importées.
- Un envoi est limité à 5 000 lignes.

Réimporter régulièrement l'export de votre annuaire tient donc les services à jour. La synchronisation automatique (SCIM, Entra ID, LDAP) est prévue.

## Désactiver un compte

**Désactiver** coupe immédiatement l'accès : les sessions ouvertes sont supprimées. L'historique (progression, résultats de campagnes) est conservé. Vous ne pouvez pas désactiver votre propre compte.
