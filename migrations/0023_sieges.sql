-- Sièges : nombre maximal de comptes actifs d'un espace client, fixé par son
-- revendeur. Contrôlé par la base pour tous les chemins (formulaire, import,
-- SCIM, SSO, réactivation), sous verrou de l'espace.
ALTER TABLE tenants ADD COLUMN seat_limit INT CHECK (seat_limit IS NULL OR seat_limit > 0);

CREATE FUNCTION users_check_seats() RETURNS trigger AS $$
DECLARE
    lim INT;
    used BIGINT;
BEGIN
    IF NOT NEW.is_active OR (TG_OP = 'UPDATE' AND OLD.is_active) THEN
        RETURN NEW;
    END IF;
    SELECT seat_limit INTO lim FROM tenants WHERE id = NEW.tenant_id FOR UPDATE;
    IF lim IS NULL THEN
        RETURN NEW;
    END IF;
    SELECT count(*) INTO used FROM users WHERE tenant_id = NEW.tenant_id AND is_active AND id <> NEW.id;
    IF used >= lim THEN
        RAISE EXCEPTION 'vigie:seat_limit' USING DETAIL = lim::text;
    END IF;
    RETURN NEW;
END $$ LANGUAGE plpgsql;
CREATE TRIGGER users_check_seats BEFORE INSERT OR UPDATE OF is_active ON users
    FOR EACH ROW EXECUTE FUNCTION users_check_seats();
