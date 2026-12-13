-- Expéditeur et relais SMTP propres à un espace (adresse chiffrée au repos),
-- et nouvelles tentatives d'envoi des simulations.
CREATE TABLE tenant_mail (
    tenant_id    UUID PRIMARY KEY REFERENCES tenants(id) ON DELETE CASCADE,
    smtp_url     TEXT NOT NULL,
    from_address TEXT NOT NULL,
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
ALTER TABLE phishing_targets ADD COLUMN send_attempts INT NOT NULL DEFAULT 0;
ALTER TABLE phishing_targets ADD COLUMN send_error TEXT;
