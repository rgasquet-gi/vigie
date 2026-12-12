# Espaces revendeurs

Un espace revendeur crée et gère les espaces de ses clients depuis la même instance. C'est le mode adapté à un intégrateur, une ESN ou un MSP.

## Activer le mode revendeur

L'espace par défaut devient revendeur avec `DEFAULT_TENANT_IS_RESELLER=true` (Helm : `config.defaultTenant.isReseller=true`). Ses administrateurs voient alors **Administration → Espaces clients**.

## Créer un espace client

Renseignez :

- le **nom** du client ;
- un **identifiant** (minuscules, chiffres et tirets, par exemple `acme`) ;
- son **domaine** (par exemple `securite.acme.fr`).

Le nouvel espace hérite de votre logo et de vos couleurs. Le premier administrateur du client s'inscrit ensuite sur `https://<son domaine>/register`, puis personnalise son espace à sa marque.

## Isolation

Chaque espace est strictement séparé : utilisateurs, progression, campagnes et indicateurs sont filtrés par espace, et une session ouverte sur un espace n'est valable nulle part ailleurs, y compris sur ceux de vos clients. Le catalogue de contenus livré avec Vigie (cours, modèles, ressources) est partagé en lecture par tous les espaces.
