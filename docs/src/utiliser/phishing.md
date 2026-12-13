# Simulations de phishing

Une simulation envoie à des collaborateurs un faux e-mail d'hameçonnage, pour mesurer leur vigilance et leur apprendre à réagir. Le but est de former, jamais de piéger ou de sanctionner.

## Garde-fous intégrés

Ces règles sont inscrites dans le code et ne se désactivent pas :

- **Cibles internes uniquement** : une campagne vise les collaborateurs actifs de l'espace, éventuellement filtrés par service. Il est impossible de saisir une adresse libre.
- **Aucune collecte** : la page vue après un clic révèle immédiatement l'exercice. Elle ne contient aucun formulaire et n'enregistre rien d'autre que le clic.
- **Droits restreints et traçabilité** : seuls les administrateurs, avec double authentification, créent et lancent une campagne. Chaque création, lancement et clôture est inscrit au journal d'audit.
- **Modèles génériques** : les modèles fournis n'imitent aucune marque réelle.

Informez vos collaborateurs, en amont, que de tels exercices peuvent avoir lieu, et associez si besoin vos représentants du personnel.

## Déroulé d'une campagne

1. **Créer** : **Simulations → Nouvelle campagne**. Choisissez un nom, un modèle et les destinataires (tous ou un service). La campagne est créée en **brouillon**, avec la liste figée des cibles.
2. **Relire** : la page de la campagne affiche l'aperçu du message et la liste des destinataires.
3. **Lancer** : les e-mails partent. Une campagne ne peut être lancée qu'une seule fois.
4. **Suivre** : ouvertures, clics et signalements s'affichent par personne.
5. **Clôturer** : plus aucun événement n'est enregistré après la clôture.

## Les modèles fournis

| Modèle | Difficulté | Module associé |
|---|---|---|
| Expiration du mot de passe | Facile | Reconnaître un e-mail de phishing |
| Colis en attente | Facile | Sécurité au quotidien |
| Document partagé | Moyen | Reconnaître un e-mail de phishing |
| Facture fournisseur en attente | Difficile | Signaler un incident |

## Ce qui est mesuré

| Événement | Comment |
|---|---|
| Ouverture | Image invisible dans le message. Peu fiable : de nombreuses messageries bloquent les images |
| Clic | Ouverture du lien, qui mène à la page pédagogique |
| Signalement | Ouverture du lien de signalement `/t/r/<jeton>`, destiné à un bouton « Signaler » de la messagerie (prévu) |

Les événements ne sont enregistrés que pendant que la campagne est **en cours**.

## Lancer, étaler, planifier

Une campagne est créée en **brouillon** : relisez le message, puis choisissez sur sa page :

- **Lancer maintenant**, avec un **étalement** facultatif (4 heures à 3 jours) : chaque message part à une heure tirée au hasard dans la fenêtre, ce qui évite que les collègues se préviennent entre eux ;
- **Planifier** : date et heure de lancement (fuseau `DEFAULT_TIMEZONE`, Europe/Paris par défaut), étalement, et **répétition** facultative tous les 1, 3, 6 ou 12 mois. Chaque occurrence vise le même service, avec la liste des personnes actives au moment de son lancement ; cochez **Changer de modèle** pour tirer à chaque fois un autre modèle de même difficulté.

Une campagne planifiée peut être lancée plus tôt ou remise en brouillon (**Annuler la planification**). Les lancements et les envois étalés sont assurés par la tâche de fond (toutes les minutes par défaut, `JOBS_INTERVAL_SECONDS`) ; avec plusieurs réplicas, une seule instance s'en charge.

## Envoi

Les e-mails partent par le relais SMTP de l'instance (`MAIL_MODE=smtp`), au nom de l'espace. En `MAIL_MODE=log`, ils sont seulement journalisés. Si un envoi échoue en cours de campagne, relancez-la : seules les personnes qui n'ont rien reçu sont visées. Voir [Configuration](../demarrer/configuration.md#envoi-des-e-mails).

## Affiches QR (quishing)

Un QR code collé dans les locaux peut mener vers un faux site. **Simulations → Affiches QR** crée une affiche d'exercice au format A4, à imprimer et à exposer :

- quatre accroches réalistes : Wi-Fi invités, enquête de satisfaction, renouvellement des badges, parking ;
- l'affiche ne porte pas la marque de l'espace : elle imite une communication interne ordinaire ;
- chaque affiche a son propre lien ; un scan mène à une page pédagogique qui explique les bons réflexes et ne collecte rien.

Les scans sont comptés **de façon anonyme** : Vigie enregistre seulement leur date, sans adresse IP ni identité. Le tableau des affiches indique le nombre de scans et le dernier scan de chacune. **Clôturer** une affiche arrête le comptage ; pensez à la retirer des murs.
