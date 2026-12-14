# Premiers pas de l'administrateur

Voici l'ordre conseillé pour mettre en service un espace.

1. **Créez le compte administrateur.** Sur une instance neuve, le premier visiteur le crée depuis la page de connexion ; ce lien disparaît dès qu'un compte existe. Si l'instance est exposée sur Internet avant cette étape, définissez `BOOTSTRAP_TOKEN` : le jeton sera alors exigé.
2. **Activez la double authentification.** Elle est exigée pour les administrateurs et les responsables. Tant qu'elle n'est pas active, les pages d'administration redirigent vers son enrôlement : scannez le QR code avec votre application, saisissez le code, puis **notez les dix codes de secours** affichés une seule fois. Ils remplacent l'application en cas de perte du téléphone ; de nouveaux codes se génèrent depuis la même page.

   Une fois la double authentification active, chacun peut aussi ajouter une ou plusieurs **passkeys** (empreinte, visage, code de l'appareil, clé de sécurité) sur la même page : à la connexion, « Utiliser une passkey » remplace la saisie du code. Une passkey est liée au domaine de l'espace et ne peut pas être utilisée sur un faux site.

   Si une personne a perdu son téléphone et ses codes, un administrateur peut **réinitialiser sa double authentification** (Administration → Utilisateurs) : elle la reconfigure à sa prochaine connexion.
3. **Personnalisez l'espace** : nom, logo, couleurs, e-mail de support. Voir [Marque blanche et domaines](marque-blanche.md).
4. **Ajoutez les collaborateurs**, un par un ou par import CSV. Voir [Utilisateurs et import CSV](utilisateurs.md).
5. **Informez les équipes** que la formation est disponible et que des exercices de sensibilisation pourront avoir lieu.
6. **Lancez une première campagne**, une fois la formation entamée. Voir [Simulations de phishing](phishing.md).
7. **Suivez les résultats** dans le [tableau de bord](tableau-de-bord.md).

## Les rôles

| Rôle | Formation et boîte à outils | Tableau de bord et campagnes (lecture) | Administration, création et lancement de campagnes |
|---|---|---|---|
| Collaborateur | Oui | Non | Non |
| Responsable | Oui | Oui | Non |
| Administrateur | Oui | Oui | Oui |

Le rôle « responsable » convient à un manager ou à un auditeur qui doit consulter les indicateurs sans pouvoir agir.
