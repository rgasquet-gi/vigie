# Connexion SAML 2.0

Si votre annuaire ne propose pas OpenID Connect (ADFS ancien, Shibboleth, portail d'établissement…), le satellite **Connexion SAML** permet à vos collaborateurs de se connecter à Vigie avec leur compte habituel. Il joue le rôle de *fournisseur de service* SAML 2.0.

Un bouton s'ajoute sur la page de connexion des espaces où le module est actif. La double authentification est alors gérée par votre fournisseur d'identité, comme pour l'[OpenID Connect](sso.md).

## Installer

```yaml
extensions:
  - slug: saml
    name: Connexion SAML
    menu: SAML
    roles: [admin]
    loginLabel: Se connecter avec le compte de l'entreprise
    image:
      repository: rgasquet-gi/vigie-saml
    persistence:
      enabled: true
```

`loginLabel` (`login_label` dans la variable `EXTENSIONS`) fait du satellite un *fournisseur de connexion* : c'est le texte du bouton de la page de connexion. Activez ensuite le module dans chaque espace concerné.

## Configurer

Dans **SAML** (administrateurs), la page donne d'abord ce qu'il faut déclarer chez votre fournisseur d'identité :

| Élément | Valeur |
|---|---|
| Identifiant (Entity ID) | `https://votre-espace/m/saml/public/metadata` |
| Adresse de retour (ACS, liaison POST) | `https://votre-espace/m/saml/public/acs` |
| Métadonnées | à télécharger depuis la page, ou à donner par adresse au fournisseur |
| Attributs | adresse e-mail (`mail`, la revendication `emailaddress` d'ADFS, ou un NameID au format e-mail) ; nom affiché facultatif |

Renseignez ensuite votre fournisseur : son identifiant, son adresse de connexion unique (liaison HTTP-Redirect) et son **certificat de signature** au format PEM.

| Option | Effet |
|---|---|
| Domaines autorisés | seules ces adresses peuvent se connecter (vide : toutes) |
| Créer le compte à la première connexion | sinon, seuls les comptes déjà présents (invités, SCIM, LDAP) peuvent entrer |
| Connexions lancées depuis le portail du fournisseur | accepte les réponses non sollicitées (portail ADFS, « Mes applications ») ; désactivé par défaut |

Les comptes sont associés comme pour l'OpenID Connect : par l'identifiant SAML s'il est déjà connu, sinon par l'adresse e-mail.

## Ce que le satellite vérifie

- la signature (réponse ou assertion), avec le seul certificat déclaré ; seul le contenu signé est lu ;
- une assertion unique, non chiffrée ;
- l'émetteur, l'audience (votre Entity ID) et le destinataire (votre ACS) ;
- les dates de validité, avec deux minutes de tolérance d'horloge (`SAML_CLOCK_SKEW`) ;
- la correspondance avec la requête envoyée (`InResponseTo`) et le rejeu d'une assertion déjà utilisée ;
- l'absence d'entités XML externes.

Il rend ensuite la main à Vigie par un jeton signé valable une minute et à usage unique ; Vigie vérifie le domaine, retrouve ou crée le compte et ouvre la session.

Les assertions chiffrées et les requêtes signées ne sont pas prises en charge : demandez à votre fournisseur de signer les assertions sans les chiffrer (le transport reste en HTTPS).
