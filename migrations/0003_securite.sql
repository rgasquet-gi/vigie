-- Vigie — durcissement (audit de décembre 2026)
-- SPDX-License-Identifier: Apache-2.0

-- V1 : seul l'espace racine d'une instance peut créer son premier
-- administrateur depuis /register. Les espaces clients reçoivent le leur
-- à la création, par le revendeur.
ALTER TABLE tenants ADD COLUMN allow_self_bootstrap BOOLEAN NOT NULL DEFAULT FALSE;
UPDATE tenants SET allow_self_bootstrap = TRUE WHERE parent_id IS NULL;

-- V7 : dernier pas de temps TOTP accepté, pour refuser le rejeu d'un code.
ALTER TABLE users ADD COLUMN totp_last_step BIGINT;

-- V4 : un domaine n'est routé qu'une fois sa propriété vérifiée (DNS TXT).
ALTER TABLE tenant_domains ADD COLUMN verification_token TEXT;
UPDATE tenant_domains SET verification_token = replace(gen_random_uuid()::text, '-', '') WHERE verification_token IS NULL;

-- V2, V3 : limitation des tentatives d'authentification.
CREATE TABLE auth_throttle (
    id          BIGSERIAL PRIMARY KEY,
    key         TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX auth_throttle_key_idx ON auth_throttle(key, created_at);
