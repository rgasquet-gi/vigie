# Simulations par SMS

Le satellite **Simulations SMS** envoie des SMS piégés (*smishing*) aux téléphones professionnels. Une personne qui clique tombe sur une page d'explication aux couleurs de votre espace et peut recevoir aussitôt un module de formation.

C'est un [module satellite](satellites.md) : il est fourni avec Vigie, mais déployé à part et activé seulement là où il sert.

## Installer

Avec le chart Helm :

```yaml
extensions:
  - slug: sms
    name: Simulations SMS
    menu: SMS
    roles: [admin, manager]
    events: []
    image:
      repository: rgasquet-gi/vigie-sms
    persistence:
      enabled: true
    env:
      - name: SMS_PROVIDER
        value: twilio            # log (défaut), twilio ou brevo
      - name: TWILIO_ACCOUNT_SID
        valueFrom: {secretKeyRef: {name: twilio, key: sid}}
      - name: TWILIO_AUTH_TOKEN
        valueFrom: {secretKeyRef: {name: twilio, key: token}}
      - name: TWILIO_FROM
        value: "+33700000000"
```

Avec Docker, lancez l'image `ghcr.io/rgasquet-gi/vigie-sms` avec `VIGIE_URL` (adresse interne de Vigie), `VIGIE_EXTENSION_SECRET` (le secret déclaré dans `EXTENSION_SECRET_SMS`) et un volume sur `/data`, puis déclarez-la dans `EXTENSIONS`.

| Variable | Rôle |
|---|---|
| `SMS_PROVIDER` | `log` : SMS journalisés sans être envoyés (évaluation) ; `twilio` ou `brevo` : envoi réel |
| `SMS_SENDER` | Nom d'expéditeur (Brevo ; 11 caractères, selon les opérateurs) |
| `SMS_RATE` | SMS envoyés par seconde (5 par défaut) |
| `TWILIO_ACCOUNT_SID`, `TWILIO_AUTH_TOKEN`, `TWILIO_FROM` | Compte Twilio |
| `BREVO_API_KEY` | Clé d'API Brevo |

Les campagnes sont conservées dans une base SQLite sur le volume `/data` ; gardez une seule réplique.

## Préparer les numéros

Seules les personnes dont le **téléphone** est renseigné reçoivent les SMS : formulaire d'ajout, 5ᵉ colonne de l'[import CSV](utilisateurs.md#importer-un-fichier-csv) ou attribut SCIM `phoneNumbers`. Utilisez uniquement des numéros professionnels.

## Lancer une campagne

Menu **SMS → Nouvelle campagne** (administrateurs) :

1. donnez un nom et rédigez le message : `{prenom}` et `{lien}` sont remplacés pour chaque personne ; 160 caractères tiennent dans un SMS ;
2. choisissez le service visé, ou tous ;
3. choisissez éventuellement le module assigné à qui clique.

Les SMS partent aussitôt, au rythme réglé. Le lien mène à l'adresse de votre espace (`/m/sms/public/c/…`).

Les responsables consultent les campagnes et leurs résultats : envois, clics et taux par service, et détail par personne.

## Avant la première campagne

Une simulation par SMS touche un appareil souvent personnel dans son usage. Informez les représentants du personnel et les équipes de la démarche (sans dévoiler les dates), limitez-vous aux numéros professionnels et présentez les résultats par service plutôt que nominativement.
