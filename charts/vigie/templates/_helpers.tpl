{{/* Nom court du chart. */}}
{{- define "vigie.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/* Nom complet des ressources. */}}
{{- define "vigie.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{- define "vigie.postgresql.fullname" -}}
{{- printf "%s-postgresql" (include "vigie.fullname" .) | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "vigie.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "vigie.commonLabels" -}}
helm.sh/chart: {{ include "vigie.chart" . }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/part-of: vigie
{{- end }}

{{- define "vigie.baseSelectorLabels" -}}
app.kubernetes.io/name: {{ include "vigie.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{- define "vigie.selectorLabels" -}}
{{ include "vigie.baseSelectorLabels" . }}
app.kubernetes.io/component: app
{{- end }}

{{- define "vigie.labels" -}}
{{ include "vigie.commonLabels" . }}
{{ include "vigie.selectorLabels" . }}
{{- end }}

{{- define "vigie.postgresql.selectorLabels" -}}
{{ include "vigie.baseSelectorLabels" . }}
app.kubernetes.io/component: postgresql
{{- end }}

{{- define "vigie.postgresql.labels" -}}
{{ include "vigie.commonLabels" . }}
{{ include "vigie.postgresql.selectorLabels" . }}
{{- end }}

{{- define "vigie.serviceAccountName" -}}
{{- if .Values.serviceAccount.create }}
{{- default (include "vigie.fullname" .) .Values.serviceAccount.name }}
{{- else }}
{{- default "default" .Values.serviceAccount.name }}
{{- end }}
{{- end }}

{{/* Référence d'image : [registre/]dépôt:tag. */}}
{{- define "vigie.image" -}}
{{- $tag := default .Chart.AppVersion .Values.image.tag -}}
{{- if .Values.image.registry -}}
{{- printf "%s/%s:%s" .Values.image.registry .Values.image.repository $tag -}}
{{- else -}}
{{- printf "%s:%s" .Values.image.repository $tag -}}
{{- end -}}
{{- end }}

{{- define "vigie.postgresql.image" -}}
{{- $i := .Values.postgresql.image -}}
{{- if $i.registry -}}
{{- printf "%s/%s:%s" $i.registry $i.repository $i.tag -}}
{{- else -}}
{{- printf "%s:%s" $i.repository $i.tag -}}
{{- end -}}
{{- end }}

{{/* "true" si la cible est OpenShift (forcé ou détecté). */}}
{{- define "vigie.isOpenshift" -}}
{{- $mode := toString .Values.global.openshift -}}
{{- if eq $mode "true" -}}
true
{{- else if and (eq $mode "auto") (.Capabilities.APIVersions.Has "route.openshift.io/v1") -}}
true
{{- end -}}
{{- end }}

{{/* Liste des hôtes publics (Route puis Ingress). */}}
{{- define "vigie.hosts" -}}
{{- $hosts := list -}}
{{- if and .Values.route.enabled .Values.route.host -}}
{{- $hosts = append $hosts .Values.route.host -}}
{{- end -}}
{{- if .Values.ingress.enabled -}}
{{- range .Values.ingress.hosts -}}
{{- $hosts = append $hosts .host -}}
{{- end -}}
{{- end -}}
{{- join "," (uniq $hosts) -}}
{{- end }}

{{- define "vigie.publicBaseUrl" -}}
{{- if .Values.config.publicBaseUrl -}}
{{- .Values.config.publicBaseUrl -}}
{{- else -}}
{{- $hosts := include "vigie.hosts" . -}}
{{- if $hosts -}}
{{- printf "https://%s" (first (splitList "," $hosts)) -}}
{{- else -}}
http://localhost:8080
{{- end -}}
{{- end -}}
{{- end }}

{{- define "vigie.tenantDomains" -}}
{{- $domains := concat (list "localhost" "127.0.0.1") .Values.config.defaultTenant.domains -}}
{{- $hosts := include "vigie.hosts" . -}}
{{- if $hosts -}}
{{- $domains = concat $domains (splitList "," $hosts) -}}
{{- end -}}
{{- join "," (uniq $domains) -}}
{{- end }}

{{- define "vigie.postgresql.secretName" -}}
{{- default (include "vigie.postgresql.fullname" .) .Values.postgresql.auth.existingSecret -}}
{{- end }}

{{/*
Mot de passe du PostgreSQL embarqué : valeur fournie, sinon valeur déjà
présente dans le cluster (stable entre les mises à jour), sinon aléatoire.
*/}}
{{- define "vigie.postgresql.password" -}}
{{- if .Values.postgresql.auth.password -}}
{{- .Values.postgresql.auth.password -}}
{{- else -}}
{{- $existing := lookup "v1" "Secret" .Release.Namespace (include "vigie.postgresql.fullname" .) -}}
{{- if and $existing $existing.data (index $existing.data "password") -}}
{{- index $existing.data "password" | b64dec -}}
{{- else -}}
{{- randAlphaNum 32 -}}
{{- end -}}
{{- end -}}
{{- end }}

{{/* Contrôles de cohérence des valeurs. */}}
{{- define "vigie.validate" -}}
{{- if and (not .Values.database.existingSecret) (not .Values.database.url) (not .Values.postgresql.enabled) -}}
{{- fail "Aucune base configurée : définissez database.existingSecret, database.url ou postgresql.enabled=true." -}}
{{- end -}}
{{- if and .Values.route.enabled (not .Values.route.host) -}}
{{- fail "route.enabled=true exige route.host (le domaine sert aussi à identifier l'espace)." -}}
{{- end -}}
{{- if and (eq .Values.config.mailMode "smtp") (not .Values.config.smtpUrlSecret) (not .Values.extraEnv) -}}
{{- fail "config.mailMode=smtp exige config.smtpUrlSecret (Secret contenant la clé SMTP_URL)." -}}
{{- end -}}
{{- if not (has .Values.config.mailMode (list "log" "smtp")) -}}
{{- fail "config.mailMode doit valoir log ou smtp." -}}
{{- end -}}
{{- end }}

{{/* Annotations rendues en chaînes (une valeur numérique serait refusée par l'API). */}}
{{- define "vigie.annotations" -}}
{{- range $k, $v := . }}
{{ $k }}: {{ $v | toString | quote }}
{{- end }}
{{- end }}

{{/* Nom des ressources d'un satellite. */}}
{{- define "vigie.extension.fullname" -}}
{{- printf "%s-ext-%s" (include "vigie.fullname" .root) .ext.slug | trunc 63 | trimSuffix "-" -}}
{{- end }}

{{/* Adresse d'un satellite : celle fournie, sinon son Service. */}}
{{- define "vigie.extension.url" -}}
{{- if .ext.url -}}
{{- .ext.url -}}
{{- else -}}
{{- printf "http://%s:%v" (include "vigie.extension.fullname" .) (.ext.port | default 8000) -}}
{{- end -}}
{{- end }}

{{/* Secret d'un satellite : Secret existant ou Secret généré par le chart. */}}
{{- define "vigie.extension.secretName" -}}
{{- default (include "vigie.extension.fullname" .) .ext.existingSecret -}}
{{- end }}

{{/* Secret partagé généré : conservé lors des mises à jour. */}}
{{- define "vigie.extension.secret" -}}
{{- $existing := lookup "v1" "Secret" .root.Release.Namespace (include "vigie.extension.fullname" .) -}}
{{- if and $existing $existing.data (index $existing.data "EXTENSION_SECRET") -}}
{{- index $existing.data "EXTENSION_SECRET" | b64dec -}}
{{- else -}}
{{- randAlphaNum 48 -}}
{{- end -}}
{{- end }}

{{/* Déclaration EXTENSIONS (JSON) lue par Vigie. */}}
{{- define "vigie.extensions" -}}
{{- $list := list -}}
{{- range .Values.extensions -}}
{{- $e := dict "slug" .slug "name" (.name | default .slug) "url" (include "vigie.extension.url" (dict "root" $ "ext" .)) -}}
{{- with .menu }}{{ $_ := set $e "menu" . }}{{ end -}}
{{- with .roles }}{{ $_ := set $e "roles" . }}{{ end -}}
{{- with .menuRoles }}{{ $_ := set $e "menu_roles" . }}{{ end -}}
{{- with .events }}{{ $_ := set $e "events" . }}{{ end -}}
{{- with .frameOrigins }}{{ $_ := set $e "frame_origins" . }}{{ end -}}
{{- with .maxBodyMb }}{{ $_ := set $e "max_body_mb" . }}{{ end -}}
{{- with .loginLabel }}{{ $_ := set $e "login_label" . }}{{ end -}}
{{- $list = append $list $e -}}
{{- end -}}
{{- toJson $list -}}
{{- end }}
