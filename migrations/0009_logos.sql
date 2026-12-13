-- Logos hébergés par Vigie : plus besoin d'autoriser les images d'autres sites.
CREATE TABLE tenant_logos (
    tenant_id     UUID PRIMARY KEY REFERENCES tenants(id) ON DELETE CASCADE,
    content_type  TEXT NOT NULL CHECK (content_type IN ('image/png', 'image/jpeg', 'image/webp', 'image/svg+xml')),
    data          BYTEA NOT NULL,
    sha256        TEXT NOT NULL,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
