-- A cancelled serial item no longer blocks its serial number: the (product, serial) rule only
-- covers items that are not cancelled.
ALTER TABLE serial_items DROP CONSTRAINT serial_items_product_id_serial_key;

CREATE UNIQUE INDEX serial_items_live ON serial_items (product_id, serial)
    WHERE status <> 'cancelled';
