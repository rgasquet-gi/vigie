-- Bouton « Signaler » (Outlook, Gmail) : clé de l'espace et signalements de
-- messages suspects réels.
ALTER TABLE tenants ADD COLUMN report_key TEXT UNIQUE;

CREATE TABLE suspicious_reports (
    id BIGSERIAL PRIMARY KEY,
    tenant_id UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    source TEXT NOT NULL CHECK (source IN ('outlook', 'gmail', 'autre')),
    reporter TEXT NOT NULL DEFAULT '',
    sender TEXT NOT NULL DEFAULT '',
    subject TEXT NOT NULL DEFAULT '',
    headers TEXT NOT NULL DEFAULT '',
    handled_at TIMESTAMPTZ,
    handled_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX suspicious_reports_tenant_idx ON suspicious_reports(tenant_id, created_at DESC);
