#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Métriques Prometheus et journaux JSON. Le script redémarre lui-même Vigie.
#
# Prérequis : base où le test de fumée a tourné.
# Usage : BASE=… VIGIE_BIN=./target/debug/vigie scripts/metrics-test.sh
set -u

BASE="${BASE:-http://localhost:8080}"
VIGIE_BIN="${VIGIE_BIN:-./target/debug/vigie}"
METRICS="127.0.0.1:9600"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
FAILED=0
pass() { printf '  \033[32m✓\033[0m %s\n' "$1"; }
fail() { printf '  \033[31m✗\033[0m %s\n' "$1"; FAILED=1; }
check() { if eval "$2"; then pass "$1"; else fail "$1"; fi; }

pkill -x -f "$VIGIE_BIN"; sleep 1
python3 scripts/otlp-sink.py "$TMP/otlp" 4318 > /dev/null 2>&1 &
SINK_PID=$!
LOG_FORMAT=json METRICS_ADDR="$METRICS" METRICS_TOKEN=jeton-metriques JOBS_INTERVAL_SECONDS=1 \
  OTEL_EXPORTER_OTLP_ENDPOINT=http://127.0.0.1:4318 OTEL_SERVICE_NAME=vigie-test OTEL_BSP_SCHEDULE_DELAY=500 \
  "$VIGIE_BIN" > "$TMP/vigie.log" 2>&1 &
for _ in $(seq 1 30); do curl -sf "$BASE/health" >/dev/null && break; sleep 0.5; done
curl -s -o /dev/null "$BASE/login"; curl -s -o /dev/null "$BASE/introuvable"; sleep 2

echo "Métriques"
check "sans jeton : 401" '[ "$(curl -s -o /dev/null -w "%{http_code}" "http://$METRICS/metrics")" = 401 ]'
curl -s -H "Authorization: Bearer jeton-metriques" "http://$METRICS/metrics" > "$TMP/m"
check "format Prometheus" 'grep -q "^# TYPE vigie_http_requests_total counter" "$TMP/m" && grep -q "^vigie_build_info{version=" "$TMP/m"'
check "requêtes comptées par classe" 'awk "/^vigie_http_requests_total\{status=\"2xx\"\}/ {exit !(\$2 >= 1)}" "$TMP/m" && awk "/^vigie_http_requests_total\{status=\"4xx\"\}/ {exit !(\$2 >= 1)}" "$TMP/m"'
check "histogramme des durées" 'grep -q "^vigie_http_request_duration_seconds_bucket{le=\"+Inf\"}" "$TMP/m" && grep -q "^vigie_http_request_duration_seconds_count" "$TMP/m"'
check "jauges lues en base" 'awk "/^vigie_users_active / {exit !(\$2 >= 1)}" "$TMP/m" && grep -q "^vigie_privileged_users_without_mfa " "$TMP/m"'
check "tâches de fond suivies" 'awk "/^vigie_jobs_last_success_timestamp_seconds / {exit !(\$2 > 0)}" "$TMP/m"'
check "pas de métriques sur le port de l'application" '[ "$(curl -s -o /dev/null -w "%{http_code}" "$BASE/metrics")" = 404 ]'

echo "Traces OpenTelemetry"
sleep 2
check "lots de traces exportés en OTLP/HTTP (protobuf)" 'ls "$TMP"/otlp/v1_traces-*.bin >/dev/null 2>&1 && grep -q "application/x-protobuf" "$TMP"/otlp/*.type'
check "service et requêtes décrits" 'cat "$TMP"/otlp/v1_traces-*.bin | grep -aq "vigie-test" && cat "$TMP"/otlp/v1_traces-*.bin | grep -aq "/login"'
kill $SINK_PID 2>/dev/null

echo "Journaux"
check "une ligne JSON par événement" 'grep -m1 "Vigie démarré" "$TMP/vigie.log" | python3 -c "import json,sys; d=json.loads(sys.stdin.read()); assert d[\"level\"]==\"INFO\" and \"timestamp\" in d"'

pkill -x -f "$VIGIE_BIN"; sleep 1
"$VIGIE_BIN" >> "$TMP/vigie.log" 2>&1 &
for _ in $(seq 1 30); do curl -sf "$BASE/health" >/dev/null && break; sleep 0.5; done
exit $FAILED
