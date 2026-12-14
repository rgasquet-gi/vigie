-- File d'envoi : e-mails (invitations, mots de passe, affectations, tests)
-- dont le premier envoi a échoué, retentés avec un délai croissant.
-- Le corps est chiffré au repos (il porte des liens personnels).
CREATE TABLE mail_outbox (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id       UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    to_address      TEXT NOT NULL,
    to_name         TEXT NOT NULL,
    from_name       TEXT NOT NULL,
    subject         TEXT NOT NULL,
    html            TEXT NOT NULL,
    status          TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'abandoned')),
    attempts        INT  NOT NULL DEFAULT 1,
    next_attempt_at TIMESTAMPTZ NOT NULL,
    last_error      TEXT NOT NULL DEFAULT '',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX mail_outbox_due ON mail_outbox (status, next_attempt_at);
