-- Idempotency keys and opening cost corrections (spec §18, points 50 and 51): the
-- `cost_correction` operation kind, cost adjustments that raise a cost, and the key each operation
-- was recorded with.
--
-- SQLite cannot change a table constraint, so `operations` is rebuilt as in migration 0012, with
-- 'cost_correction' added to its kinds and nothing else changed. Keeping the name keeps every
-- foreign key and the `operation_spans` view pointing at it. Foreign keys are deferred for this
-- migration's transaction: dropping the old table leaves the rows that reference an operation
-- dangling for a moment, and copying the operations back satisfies them again before the commit
-- checks them.
PRAGMA defer_foreign_keys = ON;

CREATE TABLE operations_copy (
    id TEXT NOT NULL,
    kind TEXT NOT NULL,
    op_date TEXT NOT NULL,
    contact_id TEXT,
    currency TEXT NOT NULL,
    rate_micro INTEGER,
    memo TEXT NOT NULL,
    status TEXT NOT NULL,
    related_id TEXT,
    cancels_id TEXT,
    journal_entry_id TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

-- Both copies keep the insertion order: the move to PostgreSQL reads rows in `rowid` order, so
-- that an operation comes after the one it cancels or belongs to.
INSERT INTO operations_copy (id, kind, op_date, contact_id, currency, rate_micro, memo, status,
    related_id, cancels_id, journal_entry_id, created_by, created_at)
SELECT id, kind, op_date, contact_id, currency, rate_micro, memo, status,
    related_id, cancels_id, journal_entry_id, created_by, created_at
FROM operations ORDER BY rowid;

DROP TABLE operations;

CREATE TABLE operations (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('opening', 'purchase', 'sale', 'expense', 'collection', 'payment',
        'transfer', 'owner_contribution', 'owner_withdrawal', 'inventory_adjustment', 'customer_return',
        'supplier_return', 'sale_discount', 'purchase_discount', 'asset_purchase', 'asset_disposal',
        'depreciation', 'cancellation', 'production', 'cost_correction')),
    op_date TEXT NOT NULL,
    contact_id TEXT REFERENCES contacts (id),
    currency TEXT NOT NULL,
    rate_micro INTEGER,
    memo TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('active', 'cancelled')),
    related_id TEXT REFERENCES operations (id),
    cancels_id TEXT UNIQUE REFERENCES operations (id),
    journal_entry_id TEXT NOT NULL UNIQUE REFERENCES journal_entries (id),
    created_by TEXT NOT NULL REFERENCES users (id),
    created_at TEXT NOT NULL
);

-- Before the rows go back in: each one looks up the operations related to it, which without this
-- index scans the whole table every time.
CREATE INDEX operations_related ON operations (related_id);

INSERT INTO operations (id, kind, op_date, contact_id, currency, rate_micro, memo, status,
    related_id, cancels_id, journal_entry_id, created_by, created_at)
SELECT id, kind, op_date, contact_id, currency, rate_micro, memo, status,
    related_id, cancels_id, journal_entry_id, created_by, created_at
FROM operations_copy ORDER BY rowid;

DROP TABLE operations_copy;

CREATE INDEX operations_kind_date ON operations (kind, op_date);
CREATE INDEX operations_date ON operations (op_date, id);

-- What an operation took off a cost, or added to it when negative. Only the check on `amount`
-- changes; nothing references this table.
CREATE TABLE cost_adjustments_copy (
    operation_id TEXT NOT NULL,
    layer_id TEXT,
    serial_item_id TEXT,
    amount INTEGER NOT NULL
);

INSERT INTO cost_adjustments_copy (operation_id, layer_id, serial_item_id, amount)
SELECT operation_id, layer_id, serial_item_id, amount FROM cost_adjustments ORDER BY rowid;

DROP TABLE cost_adjustments;

CREATE TABLE cost_adjustments (
    operation_id TEXT NOT NULL REFERENCES operations (id),
    layer_id TEXT REFERENCES inventory_layers (id),
    serial_item_id TEXT REFERENCES serial_items (id),
    amount INTEGER NOT NULL CHECK (amount <> 0),
    CHECK ((layer_id IS NULL) <> (serial_item_id IS NULL))
);

INSERT INTO cost_adjustments (operation_id, layer_id, serial_item_id, amount)
SELECT operation_id, layer_id, serial_item_id, amount FROM cost_adjustments_copy ORDER BY rowid;

DROP TABLE cost_adjustments_copy;

CREATE INDEX cost_adjustments_operation ON cost_adjustments (operation_id);
CREATE INDEX cost_adjustments_layer ON cost_adjustments (layer_id);
CREATE INDEX cost_adjustments_serial ON cost_adjustments (serial_item_id);

-- The key a request was recorded with. `request_hash` is the SHA-256 of that request and
-- `warnings` the JSON of the warnings it was answered with.
CREATE TABLE idempotency_keys (
    key TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users (id),
    request_hash BLOB NOT NULL,
    operation_id TEXT NOT NULL UNIQUE REFERENCES operations (id),
    warnings TEXT NOT NULL
);
