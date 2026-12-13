-- Bibliothèque partagée : un revendeur partage ses modules et ses modèles de
-- simulation avec ses espaces clients, qui les voient comme le catalogue
-- (visibles, masquables, duplicables, non modifiables).
ALTER TABLE courses ADD COLUMN shared BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE phishing_templates ADD COLUMN shared BOOLEAN NOT NULL DEFAULT FALSE;

-- Élément de catalogue pour l'espace t : catalogue de Vigie, ou partagé par
-- le revendeur de t.
CREATE FUNCTION catalog_visible(owner UUID, is_shared BOOLEAN, t UUID) RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    SELECT owner IS NULL
        OR (is_shared AND owner = (SELECT parent_id FROM tenants WHERE id = t))
$$;

CREATE OR REPLACE FUNCTION course_visible(c_tenant UUID, c_id UUID, t UUID) RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    SELECT c_tenant = t
        OR (catalog_visible(c_tenant, (SELECT shared FROM courses WHERE id = c_id), t)
            AND NOT EXISTS (
               SELECT 1 FROM tenant_hidden_courses h WHERE h.tenant_id = t AND h.course_id = c_id))
$$;
