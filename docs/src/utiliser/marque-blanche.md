# Marque blanche et domaines

Chaque espace a sa propre identité. Les collaborateurs ne voient que la marque de leur organisation, jamais celle de Vigie, hormis une mention discrète du logiciel libre en pied de page.

## Personnaliser l'espace

Dans **Administration → Personnalisation** :

| Réglage | Contraintes |
|---|---|
| Nom affiché | Obligatoire |
| Logo | Fichier SVG, PNG, WebP ou JPEG de 512 Ko au plus, hébergé par Vigie |
| Couleur principale et couleur secondaire | Format `#rrggbb` |
| E-mail de support | Affiché en pied de page |

Choisissez une couleur principale assez foncée : elle sert de fond aux boutons, avec un texte blanc par-dessus.

Le logo est stocké par Vigie et servi depuis votre domaine : aucune image n'est chargée depuis un autre site. Un SVG qui contient du script, des liens ou des ressources externes est refusé ; exportez-le en « SVG simple » ou en PNG.

L'icône d'onglet du navigateur suit aussi l'espace : un carré à sa couleur principale portant l'initiale de son nom.

## Ajouter un domaine

Vigie identifie l'espace à partir du domaine de la requête. Pour servir un espace sur `securite.exemple.fr` :

1. Ajoutez le domaine dans **Personnalisation → Domaines**. Vigie affiche un jeton.
2. Publiez un enregistrement DNS `TXT` nommé `_vigie-challenge.<votre domaine>`, avec ce jeton pour valeur.
3. Cliquez sur **Vérifier**. Le domaine devient actif ; avant cela, il ne mène pas à votre espace.
4. Créez un enregistrement `CNAME` vers votre instance Vigie et configurez le certificat TLS sur votre reverse proxy ou votre Ingress.

Cette vérification empêche un espace de capter un domaine qui ne lui appartient pas. Un même domaine ne peut appartenir qu'à un seul espace. Un opérateur qui gère seul ses domaines peut la désactiver avec `DOMAIN_VERIFICATION=trust`.
