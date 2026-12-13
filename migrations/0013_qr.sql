-- Affiches QR de sensibilisation (quishing) : chaque affiche a son lien ;
-- un scan est compté de façon anonyme (date seulement, aucune donnée personnelle).
CREATE TABLE qr_posters (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id   UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    lure        TEXT NOT NULL CHECK (lure IN ('wifi', 'enquete', 'badge', 'parking')),
    location    TEXT NOT NULL DEFAULT '',
    token       TEXT NOT NULL UNIQUE,
    active      BOOLEAN NOT NULL DEFAULT TRUE,
    created_by  UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX qr_posters_tenant_idx ON qr_posters(tenant_id, created_at DESC);

CREATE TABLE qr_scans (
    id          BIGSERIAL PRIMARY KEY,
    poster_id   UUID NOT NULL REFERENCES qr_posters(id) ON DELETE CASCADE,
    scanned_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX qr_scans_poster_idx ON qr_scans(poster_id);
