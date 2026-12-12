-- Vigie — schéma initial
-- SPDX-License-Identifier: Apache-2.0
--
-- Multi-tenant : chaque ligne métier porte un tenant_id.
-- Les contenus « catalogue » (cours, modèles, ressources) peuvent avoir
-- tenant_id NULL : ils sont alors partagés par tous les tenants de l'instance.

-- ---------------------------------------------------------------------------
-- Tenants, domaines, marque blanche
-- ---------------------------------------------------------------------------
CREATE TABLE tenants (
    id             UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    parent_id      UUID REFERENCES tenants(id) ON DELETE SET NULL, -- revendeur / MSP
    slug           TEXT NOT NULL UNIQUE CHECK (slug ~ '^[a-z0-9][a-z0-9-]{1,62}$'),
    name           TEXT NOT NULL,
    logo_url       TEXT,
    primary_color  TEXT NOT NULL DEFAULT '#1f4fd1',
    accent_color   TEXT NOT NULL DEFAULT '#0e9f6e',
    support_email  TEXT,
    is_reseller    BOOLEAN NOT NULL DEFAULT FALSE,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX tenants_parent_idx ON tenants(parent_id);

CREATE TABLE tenant_domains (
    domain      TEXT PRIMARY KEY,               -- ex. securite.client.fr (sans port)
    tenant_id   UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    verified    BOOLEAN NOT NULL DEFAULT FALSE, -- vérification DNS : voir ROADMAP
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX tenant_domains_tenant_idx ON tenant_domains(tenant_id);

-- ---------------------------------------------------------------------------
-- Utilisateurs, sessions, audit
-- ---------------------------------------------------------------------------
CREATE TABLE users (
    id             UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id      UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    email          TEXT NOT NULL,
    name           TEXT NOT NULL,
    department     TEXT NOT NULL DEFAULT 'Général',
    role           TEXT NOT NULL DEFAULT 'learner' CHECK (role IN ('admin', 'manager', 'learner')),
    password_hash  TEXT,                 -- NULL si l'utilisateur passe uniquement par le SSO
    totp_secret    TEXT,                 -- base32 ; actif seulement si totp_enabled
    totp_enabled   BOOLEAN NOT NULL DEFAULT FALSE,
    external_id    TEXT,                 -- identifiant SSO / SCIM / annuaire
    is_active      BOOLEAN NOT NULL DEFAULT TRUE,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_tenant_email_uidx ON users(tenant_id, lower(email));
CREATE INDEX users_tenant_dept_idx ON users(tenant_id, department);

CREATE TABLE sessions (
    token_hash    TEXT PRIMARY KEY,      -- SHA-256 du jeton : le jeton brut n'est jamais stocké
    user_id       UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    tenant_id     UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    mfa_verified  BOOLEAN NOT NULL DEFAULT FALSE,
    expires_at    TIMESTAMPTZ NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX sessions_user_idx ON sessions(user_id);
CREATE INDEX sessions_expiry_idx ON sessions(expires_at);

CREATE TABLE audit_log (
    id          BIGSERIAL PRIMARY KEY,
    tenant_id   UUID REFERENCES tenants(id) ON DELETE CASCADE,
    user_id     UUID REFERENCES users(id) ON DELETE SET NULL,
    action      TEXT NOT NULL,
    detail      JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX audit_log_tenant_idx ON audit_log(tenant_id, created_at DESC);

-- ---------------------------------------------------------------------------
-- Module : auto-formation et quiz
-- ---------------------------------------------------------------------------
CREATE TABLE courses (
    id                UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id         UUID REFERENCES tenants(id) ON DELETE CASCADE, -- NULL = catalogue partagé
    title             TEXT NOT NULL,
    summary           TEXT NOT NULL,
    content_html      TEXT NOT NULL,
    duration_minutes  INT  NOT NULL DEFAULT 10,
    position          INT  NOT NULL DEFAULT 0,
    published         BOOLEAN NOT NULL DEFAULT TRUE,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE quiz_questions (
    id             UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    course_id      UUID NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    position       INT  NOT NULL DEFAULT 0,
    prompt         TEXT NOT NULL,
    options        JSONB NOT NULL,       -- tableau JSON de chaînes
    correct_index  INT  NOT NULL,
    explanation    TEXT NOT NULL DEFAULT ''
);
CREATE INDEX quiz_questions_course_idx ON quiz_questions(course_id, position);

CREATE TABLE course_progress (
    user_id       UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    course_id     UUID NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    best_score    INT  NOT NULL,         -- 0..100
    attempts      INT  NOT NULL DEFAULT 1,
    completed_at  TIMESTAMPTZ,           -- renseigné au premier score >= seuil de réussite
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, course_id)
);

-- ---------------------------------------------------------------------------
-- Module : simulations de phishing (sensibilisation interne)
-- ---------------------------------------------------------------------------
CREATE TABLE phishing_templates (
    id                  UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id           UUID REFERENCES tenants(id) ON DELETE CASCADE, -- NULL = catalogue partagé
    name                TEXT NOT NULL,
    subject             TEXT NOT NULL,
    sender_name         TEXT NOT NULL,
    body_html           TEXT NOT NULL,   -- variables : {{name}}, {{link}}
    difficulty          TEXT NOT NULL DEFAULT 'moyen' CHECK (difficulty IN ('facile', 'moyen', 'difficile')),
    learning_course_id  UUID REFERENCES courses(id) ON DELETE SET NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE phishing_campaigns (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id     UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    name          TEXT NOT NULL,
    template_id   UUID NOT NULL REFERENCES phishing_templates(id),
    status        TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'running', 'completed')),
    created_by    UUID REFERENCES users(id) ON DELETE SET NULL,
    launched_at   TIMESTAMPTZ,
    completed_at  TIMESTAMPTZ,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX phishing_campaigns_tenant_idx ON phishing_campaigns(tenant_id, created_at DESC);

-- Les cibles sont TOUJOURS des utilisateurs du tenant : pas d'adresse libre.
-- Aucune saisie (identifiant, mot de passe…) n'est jamais collectée.
CREATE TABLE phishing_targets (
    id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    campaign_id  UUID NOT NULL REFERENCES phishing_campaigns(id) ON DELETE CASCADE,
    user_id      UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token        TEXT NOT NULL UNIQUE,
    sent_at      TIMESTAMPTZ,
    opened_at    TIMESTAMPTZ,
    clicked_at   TIMESTAMPTZ,
    reported_at  TIMESTAMPTZ,
    UNIQUE (campaign_id, user_id)
);
CREATE INDEX phishing_targets_user_idx ON phishing_targets(user_id);

-- ---------------------------------------------------------------------------
-- Module : boîte à outils
-- ---------------------------------------------------------------------------
CREATE TABLE toolkit_resources (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id     UUID REFERENCES tenants(id) ON DELETE CASCADE, -- NULL = catalogue partagé
    category      TEXT NOT NULL,
    title         TEXT NOT NULL,
    summary       TEXT NOT NULL,
    body_html     TEXT NOT NULL DEFAULT '',
    external_url  TEXT,
    position      INT  NOT NULL DEFAULT 0,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
