-- Authentification unique OpenID Connect, configurée par espace.
CREATE TABLE tenant_sso (
    tenant_id        UUID PRIMARY KEY REFERENCES tenants(id) ON DELETE CASCADE,
    enabled          BOOLEAN NOT NULL DEFAULT FALSE,
    issuer           TEXT NOT NULL,
    client_id        TEXT NOT NULL,
    client_secret    TEXT NOT NULL,
    -- Domaines e-mail acceptés, séparés par des virgules (vide : tous).
    allowed_domains  TEXT NOT NULL DEFAULT '',
    -- Crée un compte collaborateur à la première connexion.
    auto_create      BOOLEAN NOT NULL DEFAULT TRUE,
    button_label     TEXT NOT NULL DEFAULT 'Se connecter avec le compte de l''entreprise',
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Échanges en cours (10 minutes) : state, nonce et vérificateur PKCE.
CREATE TABLE sso_states (
    state_hash     TEXT PRIMARY KEY,
    tenant_id      UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    nonce          TEXT NOT NULL,
    pkce_verifier  TEXT NOT NULL,
    redirect_uri   TEXT NOT NULL,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Une session ouverte par le SSO : la double authentification est confiée
-- au fournisseur d'identité.
ALTER TABLE sessions ADD COLUMN via_sso BOOLEAN NOT NULL DEFAULT FALSE;

CREATE UNIQUE INDEX users_tenant_external_uidx ON users(tenant_id, external_id)
    WHERE external_id IS NOT NULL;
