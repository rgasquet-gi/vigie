-- Modules satellites : livraison des événements aux satellites et numéros de
-- téléphone (simulations par SMS).
ALTER TABLE webhook_deliveries ALTER COLUMN webhook_id DROP NOT NULL;
ALTER TABLE webhook_deliveries ADD COLUMN extension TEXT;
ALTER TABLE webhook_deliveries ADD CONSTRAINT webhook_deliveries_target_check
    CHECK (webhook_id IS NOT NULL OR extension IS NOT NULL);
CREATE UNIQUE INDEX webhook_deliveries_extension_uidx ON webhook_deliveries(extension, event_id)
    WHERE extension IS NOT NULL;

ALTER TABLE users ADD COLUMN phone TEXT;
