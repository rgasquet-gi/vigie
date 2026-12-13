-- Certificats de fin de parcours (vérifiables par un code) et saisons de défis.
CREATE TABLE certificates (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id   UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    user_id     UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    code        TEXT NOT NULL UNIQUE,
    modules     INT  NOT NULL,
    issued_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX certificates_user_idx ON certificates(user_id, issued_at DESC);

CREATE TABLE seasons (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id   UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    starts_on   DATE NOT NULL,
    ends_on     DATE NOT NULL CHECK (ends_on >= starts_on),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX seasons_tenant_idx ON seasons(tenant_id, starts_on);
