-- Product SKUs and names are unique regardless of upper/lower case. The comparison keys are
-- computed in Rust (`product_key`: trimmed, Unicode-lowercased) so both engines fold the same
-- way. They are NULL until the startup backfill fills them for the products that already
-- exist; NULLs never collide in a unique index, so a product without a SKU has none.
-- The existing case-sensitive unique constraint on sku stays: the key index is the stricter
-- rule. The indexes cannot be called products_sku_key / products_name_key, because
-- products_sku_key is already the name of the index behind that constraint.
ALTER TABLE products ADD COLUMN sku_key TEXT;
ALTER TABLE products ADD COLUMN name_key TEXT;

CREATE UNIQUE INDEX products_sku_ci_unique ON products (sku_key);
CREATE UNIQUE INDEX products_name_ci_unique ON products (name_key);
