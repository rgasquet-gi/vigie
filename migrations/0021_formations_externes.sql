-- Formations suivies ailleurs (paquets SCORM du satellite, plateforme tierce),
-- déclarées par l'API : elles figurent dans la progression et le rapport.
CREATE TABLE external_completions (
    id BIGSERIAL PRIMARY KEY,
    tenant_id UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    source TEXT NOT NULL,
    reference TEXT NOT NULL,
    title TEXT NOT NULL,
    score REAL,
    completed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, user_id, source, reference)
);
CREATE INDEX external_completions_user_idx ON external_completions(user_id);
