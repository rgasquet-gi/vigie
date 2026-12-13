-- Rétention et effacement (RGPD), réglés par espace.
ALTER TABLE tenants ADD COLUMN erase_inactive_months INT
    CHECK (erase_inactive_months IS NULL OR erase_inactive_months BETWEEN 1 AND 120);
ALTER TABLE tenants ADD COLUMN log_retention_months INT DEFAULT 12
    CHECK (log_retention_months IS NULL OR log_retention_months BETWEEN 1 AND 120);

-- Date de désactivation, tenue par la base quel que soit le chemin
-- (administration, import, SCIM, SSO).
ALTER TABLE users ADD COLUMN deactivated_at TIMESTAMPTZ;
UPDATE users SET deactivated_at = now() WHERE NOT is_active;
CREATE FUNCTION users_track_deactivation() RETURNS trigger AS $$
BEGIN
    IF NEW.is_active THEN
        NEW.deactivated_at := NULL;
    ELSIF OLD.is_active OR OLD.deactivated_at IS NULL THEN
        NEW.deactivated_at := COALESCE(OLD.deactivated_at, now());
    END IF;
    RETURN NEW;
END $$ LANGUAGE plpgsql;
CREATE TRIGGER users_track_deactivation BEFORE UPDATE OF is_active ON users
    FOR EACH ROW EXECUTE FUNCTION users_track_deactivation();
CREATE INDEX users_deactivated_idx ON users(tenant_id, deactivated_at) WHERE deactivated_at IS NOT NULL;
CREATE INDEX events_tenant_created_idx ON events(tenant_id, created_at);
