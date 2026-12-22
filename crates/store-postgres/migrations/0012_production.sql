-- Production (spec §7.6): the `production` operation kind, one recipe per finished good, and the
-- role of each line of a production order.
ALTER TABLE operations
    DROP CONSTRAINT operations_kind_check,
    ADD CONSTRAINT operations_kind_check CHECK (kind IN ('opening', 'purchase', 'sale', 'expense',
        'collection', 'payment', 'transfer', 'owner_contribution', 'owner_withdrawal',
        'inventory_adjustment', 'customer_return', 'supplier_return', 'sale_discount',
        'purchase_discount', 'asset_purchase', 'asset_disposal', 'depreciation', 'cancellation',
        'production'));

-- What `yield_qty` units of a finished good take. Quantities are thousandths; a line's quantity is
-- in its own `unit`, which may differ from the input product's.
CREATE TABLE recipes (
    product_id UUID PRIMARY KEY REFERENCES products (id),
    yield_qty BIGINT NOT NULL CHECK (yield_qty > 0),
    notes TEXT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    updated_by UUID NOT NULL REFERENCES users (id)
);

CREATE TABLE recipe_lines (
    product_id UUID NOT NULL REFERENCES recipes (product_id),
    line_no INTEGER NOT NULL,
    input_product_id UUID NOT NULL REFERENCES products (id),
    quantity BIGINT NOT NULL CHECK (quantity > 0),
    unit TEXT NOT NULL,
    PRIMARY KEY (product_id, line_no)
);

-- Whether a production order's line went in or came out. NULL on every other line.
ALTER TABLE operation_lines ADD COLUMN production_role TEXT
    CHECK (production_role IN ('input', 'output'));
