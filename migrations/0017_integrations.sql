-- Intégrations : journal d'événements, webhooks signés, API REST, export SIEM.
CREATE TABLE events (
    id          BIGSERIAL PRIMARY KEY,
    tenant_id   UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    type        TEXT NOT NULL,
    payload     JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX events_tenant_idx ON events(tenant_id, id);

CREATE TABLE webhooks (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id     UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    url           TEXT NOT NULL,
    format        TEXT NOT NULL DEFAULT 'vigie' CHECK (format IN ('vigie', 'splunk_hec')),
    secret        TEXT NOT NULL,          -- clé HMAC (format vigie) ou jeton HEC (format splunk_hec)
    event_types   TEXT[] NOT NULL DEFAULT '{}',   -- vide : tous les événements
    active        BOOLEAN NOT NULL DEFAULT TRUE,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX webhooks_tenant_idx ON webhooks(tenant_id);

CREATE TABLE webhook_deliveries (
    id               BIGSERIAL PRIMARY KEY,
    webhook_id       UUID NOT NULL REFERENCES webhooks(id) ON DELETE CASCADE,
    event_id         BIGINT NOT NULL REFERENCES events(id) ON DELETE CASCADE,
    attempts         INT NOT NULL DEFAULT 0,
    next_attempt_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    delivered_at     TIMESTAMPTZ,
    last_status      INT,
    last_error       TEXT,
    UNIQUE (webhook_id, event_id)
);
CREATE INDEX webhook_deliveries_due_idx ON webhook_deliveries(next_attempt_at) WHERE delivered_at IS NULL;

CREATE TABLE api_tokens (
    token_hash    TEXT PRIMARY KEY,
    tenant_id     UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    label         TEXT NOT NULL,
    can_write     BOOLEAN NOT NULL DEFAULT FALSE,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_used_at  TIMESTAMPTZ
);
CREATE INDEX api_tokens_tenant_idx ON api_tokens(tenant_id);

-- Position de l'export syslog dans le journal d'audit (une seule ligne).
CREATE TABLE siem_cursor (
    id           BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
    last_audit   BIGINT NOT NULL DEFAULT 0
);
INSERT INTO siem_cursor (id, last_audit) SELECT TRUE, COALESCE(max(id), 0) FROM audit_log;
