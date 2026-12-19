-- The VAT rates, in basis points, a line can pick from, in the order they are offered: a comma
-- list such as '1600,800,0' that GridFlow parses. The first is the default for new lines.
-- Existing installations get 16 %, 8 % and 0 %.
ALTER TABLE settings ADD COLUMN vat_rates_bp TEXT NOT NULL DEFAULT '1600,800,0';
