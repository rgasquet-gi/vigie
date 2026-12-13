-- Médias des contenus : vidéos (MP4, WebM) et sous-titres (WebVTT).
CREATE TABLE media (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id     UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    kind          TEXT NOT NULL CHECK (kind IN ('video', 'captions')),
    name          TEXT NOT NULL,
    content_type  TEXT NOT NULL CHECK (content_type IN ('video/mp4', 'video/webm', 'text/vtt')),
    size          BIGINT NOT NULL,
    sha256        TEXT NOT NULL,
    data          BYTEA NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- Stockage non compressé : la lecture d'une plage (substring) reste rapide.
ALTER TABLE media ALTER COLUMN data SET STORAGE EXTERNAL;
CREATE INDEX media_tenant_idx ON media(tenant_id, created_at DESC);
