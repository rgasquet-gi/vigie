-- Signature `Extension` des satellites : nonces déjà vus (anti-rejeu dans la
-- fenêtre de validité de 5 minutes).
CREATE TABLE extension_nonces (
    nonce      TEXT PRIMARY KEY,
    expires_at TIMESTAMPTZ NOT NULL
);
