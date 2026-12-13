# Données personnelles (RGPD)

**Administration → Données personnelles** règle la conservation des données de l'espace. La purge s'applique automatiquement, une fois par heure.

| Réglage | Par défaut | Effet |
|---|---|---|
| Comptes désactivés | jamais | Efface définitivement un compte 3, 6, 12 ou 24 mois après sa désactivation (départ d'un collaborateur, désactivation SCIM). |
| Journaux | 12 mois | Supprime au-delà de cette durée le journal d'audit, les événements de l'API et des webhooks, et les messages suspects signalés. |

## Droits des personnes

- **Accès** : dans **Utilisateurs**, « Exporter » télécharge en JSON tout ce que Vigie conserve sur un compte désactivé : profil, formation, affectations, formations externes, simulations, points, badges, certificats et journal.
- **Effacement** : désactivez le compte, puis « Effacer » et confirmez. Le compte disparaît avec sa progression, ses points, ses résultats de simulation et ses certificats ; son adresse est retirée du journal d'audit, des événements et des signalements.
- **Rectification** : modifiez le compte, réimportez-le ou laissez la synchronisation SCIM le corriger.

## Satellites et outils reliés

Un effacement publie l'événement `user.erased` (`{"user_id": …}`). Les satellites fournis avec Vigie l'appliquent : le satellite SMS efface le numéro et les résultats de la personne, et le satellite SCORM ses tentatives. Abonnez aussi vos webhooks à cet événement pour effacer les copies faites dans vos propres outils (SIEM, entrepôt de données).

## Bon à savoir

- Les statistiques déjà calculées (taux de clic d'une campagne passée, par exemple) perdent les résultats des personnes effacées.
- Les sauvegardes de la base contiennent encore les données effacées jusqu'à leur propre expiration : fixez à vos sauvegardes une durée de conservation compatible.
