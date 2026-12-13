# Bouton « Signaler »

Le bouton **Signaler** s'ajoute à Outlook et à Gmail. En un clic, un collaborateur remonte un message douteux :

- si c'est une **simulation** de Vigie, le signalement compte dans la campagne (points, badge « Bon réflexe », événement `simulation.reported`) et la personne est félicitée ;
- sinon, le message est transmis à l'équipe de sécurité : il apparaît dans **Simulations → Signalements** (expéditeur, objet, en-têtes) et une alerte part vers l'adresse de support de l'espace.

Les simulations portent l'en-tête `X-Vigie-Simulation`, que le bouton lit pour les reconnaître.

## Installer

La page **Simulations → Signalements** donne aux administrateurs la clé de signalement de l'espace et les étapes d'installation.

**Outlook (Microsoft 365)** : téléchargez le manifeste de l'espace, puis dans le centre d'administration Microsoft 365, *Paramètres → Applications intégrées → Charger des applications personnalisées*, déposez-le comme complément Office et affectez-le aux utilisateurs. Le bouton apparaît dans la lecture des messages (Outlook web, Windows et Mac ; ensemble d'API Mailbox 1.8).

**Gmail (Google Workspace)** : créez un projet Apps Script avec les fichiers de `addins/gmail` du dépôt, renseignez les propriétés du script `VIGIE_URL` (adresse de l'espace) et `VIGIE_REPORT_KEY` (la clé), déployez-le comme module complémentaire Google Workspace et installez-le pour le domaine depuis la console d'administration.

**Changer la clé** désactive les boutons déjà installés : redéployez ensuite le manifeste Outlook et mettez à jour la propriété du module Gmail.

## Délai moyen de signalement

Le temps écoulé entre l'envoi d'une simulation et son signalement mesure la rapidité de réaction de l'organisation : plus il est court, plus une vraie attaque serait contenue tôt. Il s'affiche pour chaque campagne, dans le tableau de bord et sur la page des signalements.

## Sécurité

- Le point d'entrée `/addin/report/<clé>` n'accepte que la clé de l'espace, 60 signalements par adresse IP et par quart d'heure, et des en-têtes de 32 Ko au plus.
- La page du complément Outlook est la seule de Vigie qui se laisse afficher dans un cadre, et seulement par les domaines d'Outlook.
- Un jeton de simulation d'un autre espace n'est pas compté : le message est traité comme suspect.
