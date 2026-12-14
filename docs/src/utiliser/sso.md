# Authentification unique (SSO)

Vos collaborateurs se connectent à Vigie avec le compte de l'entreprise, sans mot de passe supplémentaire. Vigie parle **OpenID Connect** : Microsoft Entra ID, Google Workspace, Okta, Keycloak, Authentik et la plupart des fournisseurs d'identité le proposent.

Chaque espace a sa propre configuration : un revendeur peut brancher chaque client sur son annuaire.

## Déclarer Vigie chez le fournisseur

Dans **Administration → Authentification unique**, Vigie affiche l'**adresse de retour** à déclarer, par exemple `https://securite.acme.fr/sso/callback`. Créez chez votre fournisseur une application web avec :

- le flux *authorization code* (Vigie utilise PKCE en S256) ;
- cette adresse de retour, sur le domaine par lequel vos collaborateurs arrivent ;
- les étendues `openid`, `email` et `profile`.

Notez l'**émetteur** (issuer), l'**identifiant client** et le **secret client**.

| Fournisseur | Émetteur |
|---|---|
| Microsoft Entra ID | `https://login.microsoftonline.com/<id du locataire>/v2.0` |
| Google Workspace | `https://accounts.google.com` |
| Keycloak | `https://<hôte>/realms/<royaume>` |
| Okta | `https://<organisation>.okta.com` |

Avec Entra ID, ajoutez la revendication facultative `email` au jeton d'identité.

## Activer le SSO

Renseignez l'émetteur, l'identifiant et le secret, puis cochez **Activer**. Vigie interroge alors le fournisseur (`/.well-known/openid-configuration`) : une erreur de saisie est signalée tout de suite. Le bouton de connexion, dont vous choisissez le texte, apparaît au-dessus du formulaire de mot de passe.

Le secret n'est jamais réaffiché ; laissez le champ vide pour le conserver.

## Comptes

À chaque connexion, Vigie cherche le compte dans cet ordre :

1. le compte déjà associé à cette identité chez le fournisseur (identifiant `sub`) ;
2. un compte de l'espace avec la même adresse e-mail, qui est alors associé ;
3. sinon, si **Créer un compte à la première connexion** est coché, un compte collaborateur est créé dans le service « Général ».

Sont refusées : une adresse que le fournisseur déclare non vérifiée, une adresse hors des **domaines autorisés** et un compte désactivé. Une fois associé, un compte est reconnu par son identifiant même si l'adresse change chez le fournisseur.

Les rôles restent gérés dans Vigie : promouvez un responsable ou un administrateur depuis **Utilisateurs**.

## Double authentification

Une session ouverte par le SSO est considérée comme authentifiée par le fournisseur, second facteur compris : Vigie ne demande pas son propre code aux administrateurs et responsables dans ce cas. **Activez la double authentification chez votre fournisseur d'identité.** La connexion par mot de passe reste possible pour les comptes qui en ont un, avec le code de Vigie.

## Fournisseur sur le réseau interne

Pour éviter que le SSO serve à sonder le réseau, Vigie refuse par défaut un émetteur en HTTP ou dont le nom pointe vers une adresse privée (boucle locale, réseaux privés, adresses de métadonnées des clouds). Il ne suit pas non plus les redirections lors de ses appels au fournisseur.

Pour un Keycloak hébergé dans le même cluster, autorisez les adresses privées : `OIDC_ALLOW_PRIVATE_NETWORKS=true` (chart : `config.oidcAllowPrivateNetworks=true`). L'émetteur doit rester en HTTPS.

## Provisionnement automatique (SCIM 2.0)

Avec SCIM, votre annuaire tient lui-même la liste des comptes : une arrivée crée le compte, un changement de service le met à jour, un départ le désactive. Vigie prend en charge la ressource **utilisateur** (pas les groupes).

Dans **Administration → Authentification unique**, section *Provisionnement automatique* :

1. créez un **jeton** et copiez-le aussitôt (il n'est affiché qu'une fois) ;
2. dans votre annuaire, déclarez l'**adresse du service** affichée (par exemple `https://securite.acme.fr/scim/v2`) et ce jeton comme *secret token* (authentification *Bearer*).

| Attribut SCIM | Dans Vigie |
|---|---|
| `userName` (adresse e-mail) | adresse de connexion |
| `displayName`, ou `name.givenName` et `name.familyName` | nom |
| `urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:department` | service |
| `phoneNumbers` (type `mobile` de préférence, format international) | téléphone |
| `active` | compte actif ou désactivé |
| `externalId` | identifiant de l'annuaire |

Garde-fous :

- les comptes créés sont des **collaborateurs** : l'annuaire ne peut jamais attribuer un rôle de responsable ou d'administrateur ;
- une suppression **désactive** le compte et ferme ses sessions, sans effacer son historique de formation ;
- le dernier administrateur actif de l'espace ne peut pas être désactivé par SCIM ;
- un jeton ne donne accès qu'à son espace ; révoquez-le depuis la même page.

Les comptes créés par SCIM se connectent par le SSO. Sans SSO, envoyez-leur une invitation depuis **Utilisateurs**.

Recherche prise en charge : `userName eq "…"` et `externalId eq "…"`, avec pagination (`startIndex`, `count`).

### Groupes

Vigie accepte aussi la ressource **Groups** : activez la synchronisation des groupes dans votre annuaire (Entra ID : *Provisioning → Mappings → Provision Microsoft Entra ID Groups*). Les groupes reçus apparaissent dans **Administration → SSO → Groupes synchronisés**, où vous associez à chacun :

- un **rôle** (collaborateur, responsable ou administrateur) ;
- un **service**.

Les règles s'appliquent à chaque changement de membres ou d'association :

- le rôle le plus élevé parmi les groupes d'une personne l'emporte ;
- le service est celui du premier groupe, par ordre alphabétique, qui en porte un ;
- une personne qui n'appartient à aucun groupe associé garde son rôle et son service ;
- le dernier administrateur actif n'est jamais rétrogradé ;
- un changement de rôle ferme les sessions ouvertes de la personne.

Opérations prises en charge : liste (filtres `displayName eq` et `externalId eq`, `excludedAttributes=members`), création, lecture, remplacement, PATCH des membres (formats Entra ID et Okta) et suppression.

## SAML

Vigie ne parle pas encore SAML 2.0. Si votre annuaire n'expose que SAML (ADFS, par exemple), placez un fournisseur intermédiaire comme Keycloak : il accepte votre SAML et présente de l'OpenID Connect à Vigie.
