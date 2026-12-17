-- A cancelled serial item no longer blocks its serial number: the (product, serial) rule only
-- covers items that are not cancelled. SQLite cannot drop a table constraint, so the table is
-- rebuilt under the same name, which keeps the foreign keys of serial_movements and
-- cost_adjustments pointing at it. Foreign keys are deferred for this migration's transaction:
-- dropping the old table leaves those rows dangling for a moment, and copying the items back
-- into the new table satisfies them again before the commit checks them.
PRAGMA defer_foreign_keys = ON;

CREATE TABLE serial_items_copy (
    id TEXT NOT NULL,
    product_id TEXT NOT NULL,
    serial TEXT NOT NULL,
    cost INTEGER NOT NULL,
    status TEXT NOT NULL
);

INSERT INTO serial_items_copy (id, product_id, serial, cost, status)
SELECT id, product_id, serial, cost, status FROM serial_items;

DROP TABLE serial_items;

CREATE TABLE serial_items (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products (id),
    serial TEXT NOT NULL,
    cost INTEGER NOT NULL CHECK (cost >= 0),
    status TEXT NOT NULL CHECK (status IN ('in_stock', 'sold', 'returned', 'written_off', 'cancelled'))
);

INSERT INTO serial_items (id, product_id, serial, cost, status)
SELECT id, product_id, serial, cost, status FROM serial_items_copy;

DROP TABLE serial_items_copy;

CREATE UNIQUE INDEX serial_items_live ON serial_items (product_id, serial)
    WHERE status <> 'cancelled';
