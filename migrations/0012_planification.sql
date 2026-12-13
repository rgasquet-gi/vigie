-- Campagnes planifiées, étalées dans le temps et récurrentes.
ALTER TABLE phishing_campaigns DROP CONSTRAINT phishing_campaigns_status_check;
ALTER TABLE phishing_campaigns ADD CONSTRAINT phishing_campaigns_status_check
    CHECK (status IN ('draft', 'scheduled', 'running', 'completed'));
ALTER TABLE phishing_campaigns ADD COLUMN scheduled_at TIMESTAMPTZ;
-- Envois répartis au hasard sur cette durée après le lancement.
ALTER TABLE phishing_campaigns ADD COLUMN spread_hours INT NOT NULL DEFAULT 0
    CHECK (spread_hours BETWEEN 0 AND 168);
-- Nouvelle occurrence planifiée tous les N mois.
ALTER TABLE phishing_campaigns ADD COLUMN recurrence_months INT
    CHECK (recurrence_months IN (1, 2, 3, 6, 12));
-- Pour une campagne récurrente : un autre modèle, de même difficulté, à chaque occurrence.
ALTER TABLE phishing_campaigns ADD COLUMN rotate_templates BOOLEAN NOT NULL DEFAULT FALSE;
-- Service visé (NULL : tout l'espace), pour recalculer les cibles d'une occurrence.
ALTER TABLE phishing_campaigns ADD COLUMN target_department TEXT;

ALTER TABLE phishing_targets ADD COLUMN send_after TIMESTAMPTZ;
CREATE INDEX phishing_targets_due_idx ON phishing_targets(send_after) WHERE sent_at IS NULL;
