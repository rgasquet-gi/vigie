-- Pont de connexion des satellites fournisseurs d'identité (SAML…) :
-- identifiants de jetons déjà consommés (anti-rejeu).
CREATE TABLE sso_bridge_jti (
    jti        TEXT PRIMARY KEY,
    expires_at TIMESTAMPTZ NOT NULL
);
