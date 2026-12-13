-- Modules activables par espace. licensed_modules : modules ouverts par
-- l'espace parent (revendeur) ou l'opérateur (NULL : tous) ; disabled_modules :
-- modules que l'espace a lui-même désactivés.
ALTER TABLE tenants ADD COLUMN licensed_modules TEXT[];
ALTER TABLE tenants ADD COLUMN disabled_modules TEXT[] NOT NULL DEFAULT '{}';

-- Même règle qu'en Rust (Tenant::has_module), pour les tâches de fond.
CREATE FUNCTION module_active(licensed TEXT[], disabled TEXT[], code TEXT) RETURNS BOOLEAN
LANGUAGE sql IMMUTABLE AS $$
    SELECT (licensed IS NULL OR code = ANY(licensed)) AND NOT (code = ANY(disabled))
$$;
