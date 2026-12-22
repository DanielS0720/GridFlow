-- Idempotency keys and opening cost corrections (spec §18, points 50 and 51): the
-- `cost_correction` operation kind, cost adjustments that raise a cost, and the key each operation
-- was recorded with.
ALTER TABLE operations
    DROP CONSTRAINT operations_kind_check,
    ADD CONSTRAINT operations_kind_check CHECK (kind IN ('opening', 'purchase', 'sale', 'expense',
        'collection', 'payment', 'transfer', 'owner_contribution', 'owner_withdrawal',
        'inventory_adjustment', 'customer_return', 'supplier_return', 'sale_discount',
        'purchase_discount', 'asset_purchase', 'asset_disposal', 'depreciation', 'cancellation',
        'production', 'cost_correction'));

-- What an operation took off a cost, or added to it when negative.
ALTER TABLE cost_adjustments
    DROP CONSTRAINT cost_adjustments_amount_check,
    ADD CONSTRAINT cost_adjustments_amount_check CHECK (amount <> 0);

-- The key a request was recorded with. `request_hash` is the SHA-256 of that request and
-- `warnings` the JSON of the warnings it was answered with.
CREATE TABLE idempotency_keys (
    key UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users (id),
    request_hash BYTEA NOT NULL,
    operation_id UUID NOT NULL UNIQUE REFERENCES operations (id),
    warnings TEXT NOT NULL
);
