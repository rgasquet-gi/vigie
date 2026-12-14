-- Langue de l'interface : réglage de l'espace (fr, en, es, de, ou auto :
-- langue du navigateur) et préférence de chaque compte (e-mails).
ALTER TABLE tenants ADD COLUMN locale TEXT NOT NULL DEFAULT 'fr'
    CHECK (locale IN ('fr', 'en', 'es', 'de', 'auto'));
ALTER TABLE users ADD COLUMN locale TEXT
    CHECK (locale IN ('fr', 'en', 'es', 'de'));
