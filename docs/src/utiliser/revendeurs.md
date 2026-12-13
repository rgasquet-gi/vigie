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
