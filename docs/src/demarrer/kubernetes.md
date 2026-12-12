# Installation sur Kubernetes

Le chart Helm est publié en OCI sur le registre GitHub : `oci://ghcr.io/rgasquet-gi/charts/vigie`. Il exige Kubernetes 1.25 ou plus récent et Helm 3.8 ou plus récent.

Par défaut, il déploie Vigie avec un **PostgreSQL embarqué**, pratique pour évaluer. En production, branchez une base hautement disponible et sauvegardée (voir [Base de données externe](#base-de-données-externe)).

Le domaine public sert aussi à identifier l'espace : les hôtes déclarés dans l'Ingress ou la Route sont automatiquement rattachés à l'espace par défaut.

## Kubernetes avec ingress-nginx

```bash
helm install vigie oci://ghcr.io/rgasquet-gi/charts/vigie \
  --namespace vigie --create-namespace \
  --set ingress.enabled=true \
  --set ingress.className=nginx \
  --set ingress.hosts[0].host=vigie.example.com \
  --set ingress.tls[0].secretName=vigie-tls \
  --set ingress.tls[0].hosts[0]=vigie.example.com
```

Avec cert-manager, ajoutez l'annotation de votre émetteur :

```bash
  --set-string 'ingress.annotations.cert-manager\.io/cluster-issuer=letsencrypt'
```

## k3s

k3s fournit Traefik comme contrôleur d'Ingress et la StorageClass `local-path`, que le chart utilise par défaut.

```bash
helm install vigie oci://ghcr.io/rgasquet-gi/charts/vigie \
  --namespace vigie --create-namespace \
  --set ingress.enabled=true \
  --set ingress.className=traefik \
  --set ingress.hosts[0].host=vigie.example.com
```

Les images existent en amd64 et en arm64 : k3s sur Raspberry Pi ou sur des instances ARM fonctionne sans réglage.

## RKE2

RKE2 fournit ingress-nginx (classe `nginx`) et applique souvent les Pod Security Standards. Le chart respecte le profil **restricted** : non root, aucune capacité Linux, système de fichiers en lecture seule, seccomp `RuntimeDefault`.

```bash
kubectl create namespace vigie
kubectl label namespace vigie pod-security.kubernetes.io/enforce=restricted

helm install vigie oci://ghcr.io/rgasquet-gi/charts/vigie \
  --namespace vigie \
  --set ingress.enabled=true \
  --set ingress.className=nginx \
  --set ingress.hosts[0].host=vigie.example.com
```

## OpenShift

Le chart détecte OpenShift (`global.openshift: auto`) grâce à l'API `route.openshift.io`. Il ne fixe alors aucun UID ni fsGroup, que la SCC **restricted-v2** attribue elle-même. Utilisez une Route plutôt qu'un Ingress :

```bash
oc new-project vigie

helm install vigie oci://ghcr.io/rgasquet-gi/charts/vigie \
  --namespace vigie \
  --set route.enabled=true \
  --set route.host=vigie.apps.example.com
```

Avec `helm template` (GitOps, Argo CD), la détection est impossible : forcez-la avec `--set global.openshift=true`.

## Base de données externe

Créez un Secret contenant l'URL de connexion complète, par exemple à partir d'un cluster [CloudNativePG](https://cloudnative-pg.io/) :

```bash
kubectl -n vigie create secret generic vigie-db \
  --from-literal=DATABASE_URL='postgres://vigie:MOT_DE_PASSE@vigie-db-rw:5432/vigie'

helm install vigie oci://ghcr.io/rgasquet-gi/charts/vigie -n vigie \
  --set postgresql.enabled=false \
  --set database.existingSecret=vigie-db
```

## Accès sans Ingress

```bash
helm install vigie oci://ghcr.io/rgasquet-gi/charts/vigie -n vigie --create-namespace \
  --set config.secureCookies=false
kubectl -n vigie port-forward svc/vigie 8080:80
```

`config.secureCookies=false` est nécessaire uniquement en HTTP local : sans HTTPS, le navigateur refuse les cookies `Secure` et la session ne tient pas.

## Vérifier l'installation

```bash
helm test vigie -n vigie
```

## Plusieurs réplicas

L'application est sans état (les sessions sont en base) : augmentez `replicaCount` ou activez `autoscaling.enabled`. Un PodDisruptionBudget est créé automatiquement au-delà d'un réplica. Les migrations de schéma sont sérialisées par un verrou PostgreSQL : plusieurs pods peuvent démarrer en même temps.

Toutes les options sont décrites dans [`values.yaml`](https://github.com/rgasquet-gi/vigie/blob/main/charts/vigie/values.yaml).
