-- What an open item was worth in the base currency, and its VAT pending, when it was created.
--
-- Reports read an open item as it stood on a past date (spec §7.7): its original values less the
-- settlements in force on that date. Cancelling the item's own operation sets its outstanding
-- values to zero, so they cannot be worked back from what is stored afterwards; these columns
-- keep them. New items get them from the values they are inserted with.
ALTER TABLE open_items ADD COLUMN original_base INTEGER NOT NULL DEFAULT 0;
ALTER TABLE open_items ADD COLUMN original_vat_pending_base INTEGER NOT NULL DEFAULT 0;

-- Items of operations that are not cancelled: what is outstanding plus what the settlements
-- that still count took off. A cancelled settlement already gave back exactly what it took, so
-- this is exact.
UPDATE open_items
SET original_base = outstanding_base + COALESCE((
        SELECT SUM(st.carrying_base)
        FROM settlements st JOIN operations so ON so.id = st.operation_id
        WHERE st.open_item_id = open_items.id AND so.status = 'active'), 0),
    original_vat_pending_base = vat_pending_base + COALESCE((
        SELECT SUM(st.vat_base)
        FROM settlements st JOIN operations so ON so.id = st.operation_id
        WHERE st.open_item_id = open_items.id AND so.status = 'active'), 0)
WHERE operation_id IN (SELECT id FROM operations WHERE status = 'active');

-- Items of cancelled sales, purchases, expenses and asset purchases: each such document has one
-- open item, created with the sum of its lines' base totals and their VAT. Exact.
UPDATE open_items
SET original_base = (
        SELECT COALESCE(SUM(l.subtotal_base + l.tax_base), 0)
        FROM operation_lines l WHERE l.operation_id = open_items.operation_id),
    original_vat_pending_base = (
        SELECT COALESCE(SUM(l.tax_base), 0)
        FROM operation_lines l WHERE l.operation_id = open_items.operation_id)
WHERE operation_id IN (
    SELECT id FROM operations
    WHERE status = 'cancelled' AND kind IN ('sale', 'purchase', 'expense', 'asset_purchase'));

-- Items of a cancelled opening. An item in the base currency was worth its amount. Exact.
UPDATE open_items
SET original_base = original
WHERE operation_id IN (SELECT id FROM operations WHERE status = 'cancelled' AND kind = 'opening')
      AND currency = (SELECT base_currency FROM settings WHERE id = 1);

-- A foreign-currency item of a cancelled opening that is the only foreign one of its kind there:
-- the opening's Accounts receivable (or payable) total less its base-currency items. Exact.
-- Several foreign items of one kind in the same cancelled opening cannot be told apart and keep
-- 0.
UPDATE open_items
SET original_base = (
        SELECT COALESCE(SUM(CASE WHEN open_items.kind = 'receivable' THEN j.debit - j.credit
                                 ELSE j.credit - j.debit END), 0)
        FROM operations o JOIN journal_lines j ON j.entry_id = o.journal_entry_id
        WHERE o.id = open_items.operation_id AND j.account_kind = 'system'
              AND j.account_key = CASE WHEN open_items.kind = 'receivable'
                                       THEN 'accounts_receivable' ELSE 'accounts_payable' END)
    - (SELECT COALESCE(SUM(b.original), 0) FROM open_items b
       WHERE b.operation_id = open_items.operation_id AND b.kind = open_items.kind
             AND b.currency = (SELECT base_currency FROM settings WHERE id = 1))
WHERE operation_id IN (SELECT id FROM operations WHERE status = 'cancelled' AND kind = 'opening')
      AND currency <> (SELECT base_currency FROM settings WHERE id = 1)
      AND (SELECT COUNT(*) FROM open_items f
           WHERE f.operation_id = open_items.operation_id AND f.kind = open_items.kind
                 AND f.currency <> (SELECT base_currency FROM settings WHERE id = 1)) = 1;

-- The VAT pending of the only item of its kind in a cancelled opening: the opening's VAT output
-- (or input) pending. Exact. With several items of one kind the VAT cannot be split and keeps 0.
UPDATE open_items
SET original_vat_pending_base = (
        SELECT COALESCE(SUM(CASE WHEN open_items.kind = 'receivable' THEN j.credit - j.debit
                                 ELSE j.debit - j.credit END), 0)
        FROM operations o JOIN journal_lines j ON j.entry_id = o.journal_entry_id
        WHERE o.id = open_items.operation_id AND j.account_kind = 'system'
              AND j.account_key = CASE WHEN open_items.kind = 'receivable'
                                       THEN 'vat_output_pending' ELSE 'vat_input_pending' END)
WHERE operation_id IN (SELECT id FROM operations WHERE status = 'cancelled' AND kind = 'opening')
      AND (SELECT COUNT(*) FROM open_items f
           WHERE f.operation_id = open_items.operation_id AND f.kind = open_items.kind) = 1;
