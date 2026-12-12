# Marque blanche et domaines

Chaque espace a sa propre identité. Les collaborateurs ne voient que la marque de leur organisation, jamais celle de Vigie, hormis une mention discrète du logiciel libre en pied de page.

## Personnaliser l'espace

Dans **Administration → Personnalisation** :

| Réglage | Contraintes |
|---|---|
| Nom affiché | Obligatoire |
| Logo | URL en `https://` ou chemin commençant par `/` |
| Couleur principale et couleur secondaire | Format `#rrggbb` |
| E-mail de support | Affiché en pied de page |

Choisissez une couleur principale assez foncée : elle sert de fond aux boutons, avec un texte blanc par-dessus.

## Ajouter un domaine

Vigie identifie l'espace à partir du domaine de la requête. Pour servir un espace sur `securite.exemple.fr` :

1. Ajoutez le domaine dans **Personnalisation → Domaines**.
2. Créez un enregistrement DNS `CNAME` vers votre instance Vigie.
3. Configurez le certificat TLS sur votre reverse proxy ou votre Ingress.

Un même domaine ne peut appartenir qu'à un seul espace. La vérification de propriété par enregistrement TXT est prévue dans une prochaine version.
