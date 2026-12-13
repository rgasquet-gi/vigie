-- Provisionnement SCIM 2.0 : jetons d'accès par espace (empreinte seulement)
-- et identifiant attribué par l'annuaire.
CREATE TABLE scim_tokens (
    token_hash    TEXT PRIMARY KEY,
    tenant_id     UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    label         TEXT NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_used_at  TIMESTAMPTZ
);
CREATE INDEX scim_tokens_tenant_idx ON scim_tokens(tenant_id);

ALTER TABLE users ADD COLUMN scim_external_id TEXT;
ALTER TABLE users ADD COLUMN updated_at TIMESTAMPTZ NOT NULL DEFAULT now();
