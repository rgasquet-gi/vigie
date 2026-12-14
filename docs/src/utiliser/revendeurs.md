# Espaces revendeurs

Un espace revendeur crée et gère les espaces de ses clients depuis la même instance. C'est le mode adapté à un intégrateur, une ESN ou un MSP.

## Activer le mode revendeur

L'espace par défaut devient revendeur avec `DEFAULT_TENANT_IS_RESELLER=true` (Helm : `config.defaultTenant.isReseller=true`). Ses administrateurs voient alors **Administration → Espaces clients**.

## Créer un espace client

Renseignez :

- le **nom** du client ;
- un **identifiant** (minuscules, chiffres et tirets, par exemple `acme`) ;
- son **domaine** (par exemple `securite.acme.fr`) ;
- le **nom et l'adresse e-mail** de son administrateur.

Le nouvel espace hérite de votre logo et de vos couleurs. Vigie crée l'administrateur du client et lui envoie une **invitation** pour choisir son mot de passe (sans envoi d'e-mails, le lien s'affiche pour que vous le transmettiez). La double authentification lui sera demandée à sa première connexion.

Le domaine du client devient actif une fois vérifié : faites publier l'enregistrement `TXT` affiché dans la liste des espaces, puis cliquez sur **Vérifier**. Voir [Marque blanche et domaines](marque-blanche.md#ajouter-un-domaine).

Un espace client n'accepte jamais d'inscription libre : personne ne peut s'en approprier l'administration.

## Isolation

Chaque espace est strictement séparé : utilisateurs, progression, campagnes et indicateurs sont filtrés par espace, et une session ouverte sur un espace n'est valable nulle part ailleurs, y compris sur ceux de vos clients. Le catalogue de contenus livré avec Vigie (cours, modèles, ressources) est partagé en lecture par tous les espaces.

## Vue d'ensemble des clients

**Espaces clients → Vue d'ensemble** réunit tous vos clients : comptes actifs et sièges, formation complétée, taux de clic et de signalement, score de risque, avec la médiane de l'ensemble.

## Sièges

Dans **Espaces clients**, « Offre » fixe aussi le nombre de **sièges** d'un client : le nombre maximal de comptes actifs. La base de données le fait respecter pour tous les chemins (ajout, import CSV, SCIM, SSO, réactivation) ; l'administrateur du client voit un message clair et peut désactiver des comptes pour libérer des sièges. Vide : illimité. Les comptes désactivés ne comptent pas.

## Licences par module

La vue d'ensemble compte aussi les **licences par module** : pour chaque module actif chez un client, le nombre de comptes actifs qui y ont accès (tous les comptes pour les modules de base ; les rôles déclarés dans `roles` pour un module satellite). Un module désactivé par le client, ou absent de son offre, ne compte pas.

« Exporter les licences (CSV) » produit une ligne par client et par module (`client;identifiant;module;sieges_utilises;sieges_max`), prête pour la facturation. L'export est journalisé (`admin.licences_exported`).

## Repère anonyme

Le tableau de bord de chaque client affiche la **médiane** des autres clients du même revendeur (formation, taux de clic, risque), sans aucun nom. Le repère n'apparaît que si au moins trois autres clients ont des comptes, pour qu'aucun résultat individuel ne puisse être déduit.

## Bibliothèque partagée

Dans **Contenus**, un revendeur peut « Partager avec mes clients » ses propres modules de formation et modèles de simulation. Chez ses clients, ils apparaissent dans le catalogue, à côté de celui de Vigie : visibles dans la formation, masquables, utilisables pour une campagne et duplicables pour être adaptés, mais non modifiables. « Ne plus partager » les retire aussitôt (les copies déjà faites restent).
