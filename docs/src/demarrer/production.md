# Mise en production

## Liste de vérification

- [ ] Vigie est servi **uniquement en HTTPS**, derrière un reverse proxy ou un Ingress, et `SECURE_COOKIES=true`.
- [ ] La base est **sauvegardée** et testée en restauration. Le PostgreSQL embarqué du chart ne fait aucune sauvegarde.
- [ ] `SECRETS_KEY` est définie (le chart la génère) et **sauvegardée à part de la base** : sans elle, les secrets chiffrés (double authentification, SSO, webhooks) sont perdus.
- [ ] L'image est **épinglée sur une version** (`0.1.0`), jamais `latest`.
- [ ] `STRICT_TENANT_DOMAINS=true` si vous hébergez plusieurs clients.
- [ ] `REQUIRE_MFA_FOR_PRIVILEGED` est resté à `true`.
- [ ] `BOOTSTRAP_TOKEN` est défini si l'instance est exposée avant la création du premier compte.
- [ ] Derrière un reverse proxy, `TRUST_PROXY_HEADERS=true` (et le proxy remplace bien `X-Forwarded-For`).
- [ ] Les collaborateurs sont **informés** qu'ils peuvent faire l'objet d'exercices de sensibilisation (charte informatique, CSE le cas échéant).

## Reverse proxy (hors Kubernetes)

Exemple avec Caddy, qui obtient et renouvelle le certificat TLS automatiquement :

```
securite.example.com {
    reverse_proxy 127.0.0.1:8080
}
```

Vigie identifie l'espace par l'en-tête `Host` : le proxy doit le transmettre tel quel (c'est le comportement par défaut de Caddy, Traefik et nginx avec `proxy_set_header Host $host`).

## Sauvegardes

Trois éléments sont à sauvegarder :

| Élément | Contenu | Comment |
|---|---|---|
| Base PostgreSQL | espaces, comptes, progression, campagnes, journal d'audit, logos et vidéos | `pg_dump`, ou sauvegarde continue (CloudNativePG, base managée) |
| `SECRETS_KEY` | clé des secrets chiffrés en base | copie hors ligne, **séparée** de la base |
| Volumes des satellites | campagnes SMS, paquets et tentatives SCORM (`/data`) | instantané du volume, ou copie du dossier |

Sauvegarde logique quotidienne :

```bash
pg_dump --format=custom --file=vigie-$(date +%F).dump "$DATABASE_URL"
```

### Restaurer

1. Arrêtez Vigie (`docker compose stop vigie` ou `kubectl scale deploy/vigie --replicas=0`).
2. Restaurez la base dans une base vide :

   ```bash
   createdb vigie
   pg_restore --no-owner --dbname="$DATABASE_URL" vigie-2026-12-13.dump
   ```

3. Redonnez à Vigie la **même** `SECRETS_KEY` : il refuse de démarrer s'il ne peut pas déchiffrer un secret, plutôt que de laisser des comptes inutilisables.
4. Redémarrez. Les migrations d'une version plus récente s'appliquent si besoin ; vérifiez `GET /health`, une connexion avec double authentification et la page **Intégrations**.

Testez cette restauration au moins une fois par trimestre, sur une autre machine : une sauvegarde jamais restaurée n'est qu'une hypothèse.

### Clé de chiffrement

Les graines de double authentification, le secret client OIDC et les clés des webhooks sont chiffrés en base (XChaCha20-Poly1305) avec `SECRETS_KEY`. Une sauvegarde de la base seule ne les expose pas ; mais pour restaurer, il faut aussi la clé. Avec le chart, elle se trouve dans le Secret `<release>-vigie-secrets-key` :

```bash
kubectl get secret vigie-secrets-key -o jsonpath='{.data.SECRETS_KEY}' | base64 -d
```

Au premier démarrage avec une clé, les secrets encore en clair sont chiffrés. Pour changer de clé : placez la nouvelle dans `SECRETS_KEY` et l'ancienne dans `SECRETS_KEY_PREVIOUS`, redémarrez (les valeurs sont rechiffrées), puis retirez l'ancienne. Vigie refuse de démarrer s'il trouve un secret qu'il ne sait pas déchiffrer.

Sur Kubernetes, préférez un opérateur qui gère les sauvegardes continues (CloudNativePG avec un stockage objet, par exemple).

## Mises à jour

Les migrations de schéma s'appliquent automatiquement au démarrage, dans une transaction, et ne sont jamais modifiées une fois publiées. Pour mettre à jour :

1. Lisez le [changelog](https://github.com/rgasquet-gi/vigie/blob/main/CHANGELOG.md).
2. Sauvegardez la base.
3. Déployez la nouvelle version : `docker compose pull && docker compose up -d`, ou `helm upgrade vigie oci://ghcr.io/rgasquet-gi/charts/vigie --version X.Y.Z --reuse-values`.

## Vérifier l'authenticité des images

Les images et le chart sont signés avec [Sigstore](https://www.sigstore.dev/) (cosign, sans clé), depuis le workflow de release du dépôt :

```bash
cosign verify ghcr.io/rgasquet-gi/vigie:0.1.0 \
  --certificate-identity-regexp '^https://github.com/rgasquet-gi/vigie/\.github/workflows/release\.yml@' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

Remplacez l'image par `ghcr.io/rgasquet-gi/charts/vigie:0.1.0` pour vérifier le chart. Chaque image embarque aussi un SBOM et une attestation de provenance :

```bash
docker buildx imagetools inspect ghcr.io/rgasquet-gi/vigie:0.1.0 --format '{{ json .SBOM }}'
```

## Supervision

- Santé : `GET /health` renvoie `ok` (utilisé par les sondes du chart).
- Journaux : sortie standard, filtrables avec `RUST_LOG` ; `LOG_FORMAT=json` produit une ligne JSON par événement (Loki, Elastic, Datadog).
- Traces OpenTelemetry : avec `OTEL_EXPORTER_OTLP_ENDPOINT`, chaque requête devient une trace (méthode, chemin, statut, durée) envoyée au collecteur (Tempo, Jaeger, Datadog, Elastic…). Chart : `config.otelEndpoint`.
- Métriques Prometheus : avec `METRICS_ADDR=0.0.0.0:9090`, `GET /metrics` sur ce port seulement, jamais sur celui de l'application (et `METRICS_TOKEN` pour exiger `Authorization: Bearer`). Chart : `metrics.enabled=true`, et `metrics.serviceMonitor.enabled=true` avec Prometheus Operator.

| Métrique | Sens |
|---|---|
| `vigie_http_requests_total{status}` | requêtes par classe de statut (une hausse de `5xx` mérite une alerte) |
| `vigie_http_request_duration_seconds` | histogramme des durées |
| `vigie_jobs_last_success_timestamp_seconds` | dernier tour réussi des tâches de fond (alerte s'il date de plus de 10 minutes) |
| `vigie_webhook_deliveries_pending`, `_failed` | file des événements et livraisons abandonnées |
| `vigie_privileged_users_without_mfa` | responsables et administrateurs sans double authentification |
| `vigie_suspicious_reports_open` | messages suspects signalés en attente de traitement |
| `vigie_users_active`, `vigie_tenants`, `vigie_campaigns_running`, `vigie_sessions_active`, `vigie_db_pool_connections` | volumétrie |
- Actions sensibles : table `audit_log` (connexions, double authentification, utilisateurs, campagnes, marque, domaines).
