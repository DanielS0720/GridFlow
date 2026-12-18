-- Report settings: the month the fiscal year starts, the tax regime behind the estimated
-- income tax (ISR) and the language reports use by default. Existing installations get the
-- defaults: a calendar fiscal year, no regime and Spanish.
ALTER TABLE settings ADD COLUMN fiscal_year_start_month INTEGER NOT NULL DEFAULT 1
    CHECK (fiscal_year_start_month BETWEEN 1 AND 12);

ALTER TABLE settings ADD COLUMN tax_regime TEXT NOT NULL DEFAULT 'none'
    CHECK (tax_regime IN ('none', 'resico_pf', 'actividad_empresarial', 'persona_moral_general', 'custom'));

ALTER TABLE settings ADD COLUMN isr_rate_bp INTEGER
    CHECK (isr_rate_bp BETWEEN 1 AND 10000);

ALTER TABLE settings ADD COLUMN isr_basis TEXT
    CHECK (isr_basis IN ('income', 'operating_profit'));

ALTER TABLE settings ADD COLUMN report_language TEXT NOT NULL DEFAULT 'es'
    CHECK (report_language IN ('es', 'en'));

-- The business identity printed on reports. Both tables hold at most one row.
CREATE TABLE business_profile (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    legal_name TEXT,
    tax_id TEXT,
    address TEXT,
    phone TEXT,
    email TEXT,
    website TEXT,
    brand_primary TEXT NOT NULL DEFAULT '#1F2937',
    brand_secondary TEXT NOT NULL DEFAULT '#4B5563',
    brand_accent TEXT NOT NULL DEFAULT '#1565C0'
);

CREATE TABLE business_logo (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    media_type TEXT NOT NULL CHECK (media_type IN ('image/png', 'image/jpeg', 'image/svg+xml')),
    bytes BLOB NOT NULL,
    sha256 BLOB NOT NULL,
    updated_at TEXT NOT NULL
);

-- An installation that already exists gets its profile row now; a new one gets it from
-- `initialize`, which writes it together with the settings.
INSERT INTO business_profile (id) SELECT 1 WHERE EXISTS (SELECT 1 FROM settings);
