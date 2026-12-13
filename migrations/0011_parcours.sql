-- Parcours assignés : par un administrateur, ou automatiquement après un clic
-- sur une simulation (formation juste à temps), avec relances par e-mail.
CREATE TABLE course_assignments (
    id                UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id         UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    user_id           UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    course_id         UUID NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    reason            TEXT NOT NULL CHECK (reason IN ('simulation', 'manual')),
    source_id         UUID,          -- campagne de simulation à l'origine, le cas échéant
    assigned_by       UUID REFERENCES users(id) ON DELETE SET NULL,
    assigned_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    due_at            TIMESTAMPTZ NOT NULL,
    completed_at      TIMESTAMPTZ,
    reminders_sent    INT NOT NULL DEFAULT 0,
    last_reminder_at  TIMESTAMPTZ
);
-- Une seule affectation en cours par personne et par module.
CREATE UNIQUE INDEX course_assignments_open_uidx ON course_assignments(user_id, course_id)
    WHERE completed_at IS NULL;
CREATE INDEX course_assignments_tenant_idx ON course_assignments(tenant_id, course_id);
