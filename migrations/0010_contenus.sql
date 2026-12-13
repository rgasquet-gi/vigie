-- Éditeur de contenus : texte source (Markdown) des cours et modèles propres à
-- un espace, et masquage de modules du catalogue commun.
ALTER TABLE courses ADD COLUMN content_md TEXT;
ALTER TABLE courses ADD COLUMN updated_at TIMESTAMPTZ NOT NULL DEFAULT now();
ALTER TABLE phishing_templates ADD COLUMN body_md TEXT;

CREATE TABLE tenant_hidden_courses (
    tenant_id  UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    course_id  UUID NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    PRIMARY KEY (tenant_id, course_id)
);

-- Un module est visible dans un espace s'il lui appartient, ou s'il vient du
-- catalogue commun et que l'espace ne l'a pas masqué.
CREATE FUNCTION course_visible(c_tenant UUID, c_id UUID, t UUID) RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    SELECT c_tenant = t
        OR (c_tenant IS NULL AND NOT EXISTS (
               SELECT 1 FROM tenant_hidden_courses h WHERE h.tenant_id = t AND h.course_id = c_id))
$$;
