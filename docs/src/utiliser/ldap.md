# Synchronisation LDAP

Pour les organisations sans fournisseur d'identité capable de SCIM, le satellite **Synchronisation LDAP** lit l'annuaire (Active Directory, OpenLDAP, FreeIPA) à intervalle régulier et tient à jour les comptes et les groupes de Vigie.

C'est un pont LDAP → SCIM : il écrit dans Vigie par le même [SCIM](sso.md#provisionnement-automatique-scim-20) qu'Entra ID ou Okta, avec sa signature de satellite. Les associations **groupe → rôle et service** (Administration → SSO) s'appliquent donc aussi aux groupes de l'annuaire.

## Installer

```yaml
extensions:
  - slug: ldap
    name: Synchronisation LDAP
    menu: Annuaire
    roles: [admin]
    image:
      repository: rgasquet-gi/vigie-ldap
    persistence:
      enabled: true
    env:
      - name: LDAP_ALLOWED_HOSTS     # facultatif : annuaires autorisés
        value: "corp.exemple.fr"
```

Le satellite doit pouvoir joindre l'annuaire (réseau interne, VPN). Sur une plateforme mutualisée, `LDAP_ALLOWED_HOSTS` limite les annuaires que les administrateurs d'espace peuvent viser.

## Configurer

Dans **Annuaire** (administrateurs) :

| Champ | Exemple |
|---|---|
| Adresse | `ldaps://dc1.corp.exemple.fr:636`, ou `ldap://…:389` avec StartTLS |
| Compte de liaison | `CN=svc-vigie,OU=Services,DC=corp,DC=exemple,DC=fr` (lecture seule) |
| Base de recherche | `OU=Utilisateurs,DC=corp,DC=exemple,DC=fr` |
| Filtre | `(&(objectClass=user)(mail=*)(!(userAccountControl:1.2.840.113556.1.4.803:=2)))` pour les comptes AD actifs |
| Identifiant stable | `objectGUID` (Active Directory) ou `entryUUID` (OpenLDAP) |
| Attributs | `mail`, `displayName`, `department`, `mobile` |

Le certificat de l'annuaire est toujours vérifié ; collez l'autorité de certification interne si besoin. La connexion est testée à l'enregistrement. Le mot de passe de liaison est chiffré au repos.

## Ce que fait une synchronisation

- crée les comptes nouveaux (collaborateurs), met à jour nom, service et téléphone des autres ;
- **désactive** les comptes synchronisés qui ne sont plus dans l'annuaire ou dans le filtre ; les comptes créés autrement ne sont jamais touchés ;
- avec l'option « groupes », crée les groupes de `memberOf` et en tient les membres à jour.

Le résultat de la dernière synchronisation (créations, mises à jour, désactivations, erreurs) s'affiche sur la page ; « Lancer la synchronisation » l'exécute aussitôt.
