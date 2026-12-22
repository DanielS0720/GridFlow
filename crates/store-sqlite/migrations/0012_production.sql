-- Production (spec §7.6): the `production` operation kind, one recipe per finished good, and the
-- role of each line of a production order.
--
-- SQLite cannot change a table constraint, so `operations` is rebuilt under the same name with
-- 'production' added to its kinds and nothing else changed. Keeping the name keeps every foreign
-- key and the `operation_spans` view pointing at it. Foreign keys are deferred for this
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
        'depreciation', 'cancellation', 'production')),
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

-- What `yield_qty` units of a finished good take. Quantities are thousandths; a line's quantity is
-- in its own `unit`, which may differ from the input product's.
CREATE TABLE recipes (
    product_id TEXT PRIMARY KEY NOT NULL REFERENCES products (id),
    yield_qty INTEGER NOT NULL CHECK (yield_qty > 0),
    notes TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    updated_by TEXT NOT NULL REFERENCES users (id)
);

CREATE TABLE recipe_lines (
    product_id TEXT NOT NULL REFERENCES recipes (product_id),
    line_no INTEGER NOT NULL,
    input_product_id TEXT NOT NULL REFERENCES products (id),
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    unit TEXT NOT NULL,
    PRIMARY KEY (product_id, line_no)
);

-- Whether a production order's line went in or came out. NULL on every other line.
ALTER TABLE operation_lines ADD COLUMN production_role TEXT
    CHECK (production_role IN ('input', 'output'));
