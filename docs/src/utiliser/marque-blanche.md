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

## Messagerie de l'espace

Par défaut, les e-mails de Vigie (invitations, rappels, simulations, alertes) partent du relais de la plateforme. **Administration → Messagerie** permet à un espace d'utiliser **son propre relais SMTP** et **son adresse d'expédition** : les messages partent alors de son domaine, signés par ses enregistrements SPF et DKIM, ce qui améliore leur délivrabilité et complète la marque blanche.

- Adresse du relais : `smtp://utilisateur:mot-de-passe@smtp.exemple.fr:587` (STARTTLS exigé) ou `smtps://…:465`. Elle est chiffrée en base et n'est plus jamais affichée.
- Un relais sur une adresse privée est refusé, sauf si l'opérateur l'autorise (`SMTP_ALLOW_PRIVATE_NETWORKS=true`) ; le contrôle est refait à chaque envoi.
- « Envoyer un e-mail de test » vérifie la configuration ; « Supprimer votre relais » revient à celui de la plateforme.

### File d'envoi

Un e-mail dont le premier envoi échoue (relais injoignable, refus temporaire) entre dans une **file d'envoi** : il est retenté après 1 min, 5 min, 30 min, 2 h puis 12 h. Après six échecs, il est abandonné, son corps effacé, et l'abandon est journalisé (`mail.abandoned`). La page **Messagerie** affiche les messages en attente et abandonnés ; la métrique `vigie_mail_queued_total` compte les entrées dans la file.

Le corps des messages en attente, qui contient des liens personnels, est chiffré au repos quand `SECRETS_KEY` est défini. L'effacement d'un compte supprime aussi ses messages en attente. Les simulations ont leurs propres tentatives (cinq, à chaque passage de la tâche de fond).

Si le relais est indisponible pendant une campagne, l'envoi ne s'arrête pas : chaque destinataire est retenté à chaque tour des tâches de fond, cinq fois au plus, et l'erreur est conservée.
