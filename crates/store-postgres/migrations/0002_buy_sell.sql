ALTER TABLE settings ADD COLUMN closed_through DATE, ADD COLUMN serial_threshold BIGINT;
UPDATE settings SET serial_threshold = 5000000 WHERE base_currency = 'MXN';

CREATE UNIQUE INDEX journal_entries_reverses ON journal_entries (reverses_id);
CREATE INDEX sessions_user ON sessions (user_id);

CREATE TABLE categories (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL,
    level TEXT NOT NULL CHECK (level IN ('revenue', 'cost_of_sales', 'operating_expenses', 'other_income', 'other_expenses', 'income_tax')),
    active BOOLEAN NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    UNIQUE (level, name)
);

CREATE TABLE contacts (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('customer', 'supplier', 'both')),
    tax_id TEXT,
    active BOOLEAN NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE money_accounts (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN ('cash', 'bank', 'card', 'other')),
    currency TEXT NOT NULL,
    active BOOLEAN NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE products (
    id UUID PRIMARY KEY,
    sku TEXT UNIQUE,
    name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('resale', 'raw_material', 'finished_good', 'service')),
    serial_tracked BOOLEAN NOT NULL,
    unit TEXT NOT NULL,
    revenue_category_id UUID REFERENCES categories (id),
    active BOOLEAN NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    CHECK (NOT (kind = 'service' AND serial_tracked))
);

CREATE TABLE operations (
    id UUID PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('opening', 'purchase', 'sale', 'expense', 'collection', 'payment',
        'transfer', 'owner_contribution', 'owner_withdrawal', 'inventory_adjustment', 'customer_return',
        'supplier_return', 'sale_discount', 'purchase_discount', 'asset_purchase', 'asset_disposal',
        'depreciation', 'cancellation')),
    op_date DATE NOT NULL,
    contact_id UUID REFERENCES contacts (id),
    currency TEXT NOT NULL,
    rate_micro BIGINT,
    memo TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('active', 'cancelled')),
    related_id UUID REFERENCES operations (id),
    cancels_id UUID UNIQUE REFERENCES operations (id),
    journal_entry_id UUID NOT NULL UNIQUE REFERENCES journal_entries (id),
    created_by UUID NOT NULL REFERENCES users (id),
    created_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX operations_kind_date ON operations (kind, op_date);
CREATE INDEX operations_related ON operations (related_id);

CREATE TABLE operation_lines (
    operation_id UUID NOT NULL REFERENCES operations (id),
    line_no INTEGER NOT NULL,
    product_id UUID REFERENCES products (id),
    category_id UUID REFERENCES categories (id),
    fixed_asset_id UUID,
    description TEXT NOT NULL,
    quantity BIGINT,
    unit_price BIGINT,
    subtotal BIGINT NOT NULL,
    tax_kind TEXT NOT NULL CHECK (tax_kind IN ('rate', 'exempt')),
    tax_bp INTEGER,
    tax BIGINT NOT NULL,
    total BIGINT NOT NULL,
    subtotal_base BIGINT NOT NULL,
    tax_base BIGINT NOT NULL,
    cost_base BIGINT NOT NULL DEFAULT 0,
    source_operation_id UUID,
    source_line_no INTEGER,
    PRIMARY KEY (operation_id, line_no),
    CHECK ((source_operation_id IS NULL) = (source_line_no IS NULL)),
    FOREIGN KEY (source_operation_id, source_line_no) REFERENCES operation_lines (operation_id, line_no)
);

CREATE TABLE inventory_layers (
    id UUID PRIMARY KEY,
    product_id UUID NOT NULL REFERENCES products (id),
    operation_id UUID NOT NULL REFERENCES operations (id),
    line_no INTEGER NOT NULL,
    layer_date DATE NOT NULL,
    qty_in BIGINT NOT NULL CHECK (qty_in > 0),
    cost_in BIGINT NOT NULL CHECK (cost_in >= 0),
    qty_remaining BIGINT NOT NULL CHECK (qty_remaining >= 0 AND qty_remaining <= qty_in),
    cost_remaining BIGINT NOT NULL CHECK (cost_remaining >= 0),
    active BOOLEAN NOT NULL
);

CREATE INDEX inventory_layers_fifo ON inventory_layers (product_id, layer_date, id);

CREATE TABLE inventory_consumptions (
    operation_id UUID NOT NULL REFERENCES operations (id),
    line_no INTEGER NOT NULL,
    layer_id UUID NOT NULL REFERENCES inventory_layers (id),
    quantity BIGINT NOT NULL CHECK (quantity > 0),
    cost BIGINT NOT NULL CHECK (cost >= 0),
    PRIMARY KEY (operation_id, line_no, layer_id)
);

CREATE TABLE serial_items (
    id UUID PRIMARY KEY,
    product_id UUID NOT NULL REFERENCES products (id),
    serial TEXT NOT NULL,
    cost BIGINT NOT NULL CHECK (cost >= 0),
    status TEXT NOT NULL CHECK (status IN ('in_stock', 'sold', 'returned', 'written_off', 'cancelled')),
    UNIQUE (product_id, serial)
);

CREATE TABLE serial_movements (
    serial_item_id UUID NOT NULL REFERENCES serial_items (id),
    operation_id UUID NOT NULL REFERENCES operations (id),
    line_no INTEGER NOT NULL,
    direction TEXT NOT NULL CHECK (direction IN ('in', 'out')),
    cost BIGINT NOT NULL,
    PRIMARY KEY (serial_item_id, operation_id)
);

CREATE TABLE open_items (
    id UUID PRIMARY KEY,
    operation_id UUID NOT NULL REFERENCES operations (id),
    kind TEXT NOT NULL CHECK (kind IN ('receivable', 'payable')),
    contact_id UUID REFERENCES contacts (id),
    currency TEXT NOT NULL,
    due_date DATE,
    original BIGINT NOT NULL CHECK (original > 0),
    outstanding BIGINT NOT NULL CHECK (outstanding >= 0 AND outstanding <= original),
    outstanding_base BIGINT NOT NULL,
    vat_pending_base BIGINT NOT NULL,
    active BOOLEAN NOT NULL
);

CREATE INDEX open_items_kind ON open_items (kind, active, outstanding);
CREATE INDEX open_items_operation ON open_items (operation_id);

CREATE TABLE settlements (
    id UUID PRIMARY KEY,
    operation_id UUID NOT NULL REFERENCES operations (id),
    open_item_id UUID NOT NULL REFERENCES open_items (id),
    amount BIGINT NOT NULL CHECK (amount > 0),
    carrying_base BIGINT NOT NULL,
    paid_base BIGINT NOT NULL,
    vat_base BIGINT NOT NULL
);

CREATE INDEX settlements_open_item ON settlements (open_item_id);

CREATE TABLE money_movements (
    id UUID PRIMARY KEY,
    operation_id UUID NOT NULL REFERENCES operations (id),
    account_id UUID NOT NULL REFERENCES money_accounts (id),
    amount BIGINT NOT NULL,
    amount_base BIGINT NOT NULL
);

CREATE INDEX money_movements_account ON money_movements (account_id);

CREATE TABLE fixed_assets (
    id UUID PRIMARY KEY,
    operation_id UUID NOT NULL REFERENCES operations (id),
    name TEXT NOT NULL,
    category TEXT NOT NULL CHECK (category IN ('computer', 'furniture', 'machinery', 'vehicle', 'other')),
    cost_base BIGINT NOT NULL CHECK (cost_base > 0),
    annual_rate_bp INTEGER NOT NULL CHECK (annual_rate_bp > 0 AND annual_rate_bp <= 10000),
    in_service_date DATE NOT NULL,
    depreciated_through DATE,
    accumulated_base BIGINT NOT NULL CHECK (accumulated_base >= 0 AND accumulated_base <= cost_base),
    status TEXT NOT NULL CHECK (status IN ('active', 'disposed', 'cancelled')),
    disposal_operation_id UUID REFERENCES operations (id)
);
