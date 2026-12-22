BEGIN TRANSACTION;
CREATE TABLE _sqlx_migrations (
    version BIGINT PRIMARY KEY,
    description TEXT NOT NULL,
    installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    success BOOLEAN NOT NULL,
    checksum BLOB NOT NULL,
    execution_time BIGINT NOT NULL
);
INSERT INTO "_sqlx_migrations" VALUES(1,'init','2026-12-22 00:50:24',1,X'ED988659AC0D830DADDFB5A0CEC2D6CB439305AFDA4D01210A366AACD6626639AF0889DE946CA34E12FA6458F3988EC3',1659100);
INSERT INTO "_sqlx_migrations" VALUES(2,'buy sell','2026-12-22 00:50:24',1,X'7614AD6FFB60EFD0E375340254FB3A3B5C8CE647252D897E5F3C38C99CC52D7ACB47C697F9F8D15276182957730C594F',4001800);
INSERT INTO "_sqlx_migrations" VALUES(3,'cancellations','2026-12-22 00:50:24',1,X'27B7BBADE2CFB2CA87217BA09B7D05D2F420AFD241A5F7C8D339CCB7F3B283A038B829C0B53597B86C9EB7422F402228',1248400);
INSERT INTO "_sqlx_migrations" VALUES(4,'serial reuse','2026-12-22 00:50:24',1,X'D1D928233701AAD6E76F6C0E87E38437D5CA3D0CC8CA47AC2FA2969B986C8078212FA7DDC078B5A8421139D815BD40CD',1915000);
INSERT INTO "_sqlx_migrations" VALUES(5,'product keys','2026-12-22 00:50:24',1,X'7C88DAB9492BBA092AA8237872BAA5525D3723B74BE3920A79CE43BFCC9D8120DC63269A899958429B92D87851AD6E01',1993400);
INSERT INTO "_sqlx_migrations" VALUES(6,'serial reuse live','2026-12-22 00:50:24',1,X'21A7BFC9444C39101D81FBBAD057055A060DC0B62195B590DAE5DFD0BAA94F5A56A90516A8F22C60E714964ADA1661CC',1967000);
INSERT INTO "_sqlx_migrations" VALUES(7,'report settings','2026-12-22 00:50:24',1,X'8EED9B313409AA1B2E1A1FF630F764AC5F831F47C92C5449EDDAF52CC92116C0BEFF7CBE5D1D42289EFBF2FCC530B33B',3990800);
INSERT INTO "_sqlx_migrations" VALUES(8,'report reads','2026-12-22 00:50:24',1,X'8489E7F1295DE19DFE785EBB7919B43592F32E083D9BA8F3B55DA8329650E98309115209203DC4E045B1C1523B392E6F',3996900);
INSERT INTO "_sqlx_migrations" VALUES(9,'open item original base','2026-12-22 00:50:24',1,X'C387F55BA10644BC461730D1A096B870CC06FA60F98948C1A2DCB63EE552006712E3BFA90A90345FE4E47314537C0A5B',3964900);
INSERT INTO "_sqlx_migrations" VALUES(10,'report indexes','2026-12-22 00:50:24',1,X'6C3AAD572F33C473443E02F4270F6C8929DEA56A946E9C2BCE61672D40BC939B9F291E226AF8E4104D82DCBCD9DF17E9',2015300);
INSERT INTO "_sqlx_migrations" VALUES(11,'vat rates','2026-12-22 00:50:24',1,X'E325D203FFC2DB368AF50D6DA727B6107AD44202EF44AA92A0DBDA3EAF50525B393C1B88EE2A59C1019D1B8EA9803E60',2070200);
CREATE TABLE business_logo (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    media_type TEXT NOT NULL CHECK (media_type IN ('image/png', 'image/jpeg', 'image/svg+xml')),
    bytes BLOB NOT NULL,
    sha256 BLOB NOT NULL,
    updated_at TEXT NOT NULL
);
INSERT INTO "business_logo" VALUES(1,'image/svg+xml',X'3C7376672077696474683D22313022206865696768743D2231302220786D6C6E733D22687474703A2F2F7777772E77332E6F72672F323030302F737667223E0A202020203C706174682066696C6C3D222331353635633022207374726F6B653D226E6F6E652220643D224D20302030204C2031302030204C203130203130204C2030203130205A222F3E0A3C2F7376673E0A',X'06F0DBAFFFE15E767B2FE77C16394C469FA78440C60A18CEAE857544C1F20978','2026-12-22T00:50:24.000000Z');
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
INSERT INTO "business_profile" VALUES(1,NULL,NULL,NULL,NULL,NULL,NULL,'#1F2937','#4B5563','#1565C0');
CREATE TABLE categories (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    level TEXT NOT NULL CHECK (level IN ('revenue', 'cost_of_sales', 'operating_expenses', 'other_income', 'other_expenses', 'income_tax')),
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    created_at TEXT NOT NULL,
    UNIQUE (level, name)
);
INSERT INTO "categories" VALUES('01a29b3a-6430-75dd-aa24-d17ea0632627','Ventas','revenue',1,'2026-12-22T00:50:24.944195Z');
INSERT INTO "categories" VALUES('01a29b3a-6430-75dd-aa24-d17f512638c1','Servicios','revenue',1,'2026-12-22T00:50:24.944285Z');
INSERT INTO "categories" VALUES('01a29b3a-6430-75dd-aa24-d180891ff050','Fletes de compra','cost_of_sales',1,'2026-12-22T00:50:24.944327Z');
INSERT INTO "categories" VALUES('01a29b3a-6430-75dd-aa24-d181ea656038','Renta','operating_expenses',1,'2026-12-22T00:50:24.944355Z');
INSERT INTO "categories" VALUES('01a29b3a-6430-75dd-aa24-d18200e1a7ef','Luz, agua e internet','operating_expenses',1,'2026-12-22T00:50:24.944382Z');
INSERT INTO "categories" VALUES('01a29b3a-6430-75dd-aa24-d18300deda25','Sueldos','operating_expenses',1,'2026-12-22T00:50:24.944408Z');
INSERT INTO "categories" VALUES('01a29b3a-6430-75dd-aa24-d18488014a24','Publicidad','operating_expenses',1,'2026-12-22T00:50:24.944431Z');
INSERT INTO "categories" VALUES('01a29b3a-6430-75dd-aa24-d185f057c9cb','Papelería y oficina','operating_expenses',1,'2026-12-22T00:50:24.944455Z');
INSERT INTO "categories" VALUES('01a29b3a-6430-75dd-aa24-d1866901c261','Comisiones bancarias','operating_expenses',1,'2026-12-22T00:50:24.944480Z');
INSERT INTO "categories" VALUES('01a29b3a-6430-75dd-aa24-d1878192bf81','Intereses ganados','other_income',1,'2026-12-22T00:50:24.944504Z');
INSERT INTO "categories" VALUES('01a29b3a-6430-75dd-aa24-d188db2d449c','Intereses pagados','other_expenses',1,'2026-12-22T00:50:24.944528Z');
INSERT INTO "categories" VALUES('01a29b3a-6430-75dd-aa24-d189af0f9048','ISR','income_tax',1,'2026-12-22T00:50:24.944551Z');
CREATE TABLE contacts (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('customer', 'supplier', 'both')),
    tax_id TEXT,
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    created_at TEXT NOT NULL
);
INSERT INTO "contacts" VALUES('01a29b3a-6464-70d9-988c-ae8eb8898df3','Constructora Norte','customer',NULL,1,'2026-12-22T00:50:24.996818Z');
INSERT INTO "contacts" VALUES('01a29b3a-6468-744c-a790-3aa5622e0f58','Cables USA','supplier',NULL,1,'2026-12-22T00:50:25.000791Z');
CREATE TABLE cost_adjustments (
    operation_id TEXT NOT NULL REFERENCES operations (id),
    layer_id TEXT REFERENCES inventory_layers (id),
    serial_item_id TEXT REFERENCES serial_items (id),
    amount INTEGER NOT NULL CHECK (amount > 0),
    CHECK ((layer_id IS NULL) <> (serial_item_id IS NULL))
);
INSERT INTO "cost_adjustments" VALUES('01a29b3a-64e3-73f2-9723-e652c4fabb40','01a29b3a-64db-70eb-87cb-841e3e43e1bf',NULL,500);
CREATE TABLE fixed_assets (
    id TEXT PRIMARY KEY NOT NULL,
    operation_id TEXT NOT NULL REFERENCES operations (id),
    name TEXT NOT NULL,
    category TEXT NOT NULL CHECK (category IN ('computer', 'furniture', 'machinery', 'vehicle', 'other')),
    cost_base INTEGER NOT NULL CHECK (cost_base > 0),
    annual_rate_bp INTEGER NOT NULL CHECK (annual_rate_bp > 0 AND annual_rate_bp <= 10000),
    in_service_date TEXT NOT NULL,
    depreciated_through TEXT,
    accumulated_base INTEGER NOT NULL CHECK (accumulated_base >= 0 AND accumulated_base <= cost_base),
    status TEXT NOT NULL CHECK (status IN ('active', 'disposed', 'cancelled')),
    disposal_operation_id TEXT REFERENCES operations (id)
);
INSERT INTO "fixed_assets" VALUES('01a29b3a-647d-76d7-9026-212eb6b78868','01a29b3a-647d-76d7-9026-212dbd5f613b','Office computer','computer',1200000,3000,'2027-01-08',NULL,0,'active',NULL);
CREATE TABLE inventory_consumptions (
    operation_id TEXT NOT NULL REFERENCES operations (id),
    line_no INTEGER NOT NULL,
    layer_id TEXT NOT NULL REFERENCES inventory_layers (id),
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    cost INTEGER NOT NULL CHECK (cost >= 0),
    PRIMARY KEY (operation_id, line_no, layer_id)
);
INSERT INTO "inventory_consumptions" VALUES('01a29b3a-648b-7471-afa1-82bb97ecb51a',0,'01a29b3a-6477-7478-8860-c38d8d5b98bc',50000,50000);
INSERT INTO "inventory_consumptions" VALUES('01a29b3a-64b5-7700-9cf1-5faa598e8c05',0,'01a29b3a-6477-7478-8860-c38d8d5b98bc',50000,50000);
INSERT INTO "inventory_consumptions" VALUES('01a29b3a-64b5-7700-9cf1-5faa598e8c05',0,'01a29b3a-6485-71c1-89ca-2e09aed733d7',50000,87500);
INSERT INTO "inventory_consumptions" VALUES('01a29b3a-64cd-705a-a42a-24f4921d83fb',0,'01a29b3a-6485-71c1-89ca-2e09aed733d7',5000,8750);
INSERT INTO "inventory_consumptions" VALUES('01a29b3a-650b-77a1-9613-9958c7c1954c',0,'01a29b3a-6485-71c1-89ca-2e09aed733d7',5000,8750);
CREATE TABLE inventory_layers (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products (id),
    operation_id TEXT NOT NULL REFERENCES operations (id),
    line_no INTEGER NOT NULL,
    layer_date TEXT NOT NULL,
    qty_in INTEGER NOT NULL CHECK (qty_in > 0),
    cost_in INTEGER NOT NULL CHECK (cost_in >= 0),
    qty_remaining INTEGER NOT NULL CHECK (qty_remaining >= 0 AND qty_remaining <= qty_in),
    cost_remaining INTEGER NOT NULL CHECK (cost_remaining >= 0),
    active INTEGER NOT NULL CHECK (active IN (0, 1))
);
INSERT INTO "inventory_layers" VALUES('01a29b3a-6477-7478-8860-c38d8d5b98bc','01a29b3a-645d-7474-af75-1d53dec7a5a8','01a29b3a-6476-740f-a526-ffa583f215a6',1,'2026-12-31',100000,100000,0,0,1);
INSERT INTO "inventory_layers" VALUES('01a29b3a-6485-71c1-89ca-2e09aed733d7','01a29b3a-645d-7474-af75-1d53dec7a5a8','01a29b3a-6485-71c1-89ca-2e06b8cd607c',0,'2027-01-10',100000,175000,45000,78750,1);
INSERT INTO "inventory_layers" VALUES('01a29b3a-64c6-7019-ac17-c852e18e795f','01a29b3a-645d-7474-af75-1d53dec7a5a8','01a29b3a-64c6-7019-ac17-c85089696e94',0,'2027-03-15',10000,13750,10000,13750,1);
INSERT INTO "inventory_layers" VALUES('01a29b3a-64db-70eb-87cb-841e3e43e1bf','01a29b3a-645d-7474-af75-1d53dec7a5a8','01a29b3a-64db-70eb-87cb-841b770d7162',0,'2027-03-26',10000,9500,10000,9500,1);
CREATE TABLE journal_entries (
    id TEXT PRIMARY KEY NOT NULL,
    entry_date TEXT NOT NULL,
    memo TEXT NOT NULL,
    reverses_id TEXT REFERENCES journal_entries (id),
    created_at TEXT NOT NULL
);
INSERT INTO "journal_entries" VALUES('01a29b3a-6476-740f-a526-ffa622c27cca','2026-12-31','',NULL,'2026-12-22T00:50:25.014386Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-647d-76d7-9026-213059d04814','2027-01-08','',NULL,'2026-12-22T00:50:25.021382Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-6485-71c1-89ca-2e08b0a5febf','2027-01-10','',NULL,'2026-12-22T00:50:25.029226Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-648c-76d5-bde8-dd9705440e70','2027-01-15','',NULL,'2026-12-22T00:50:25.036010Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-6493-7018-abbb-dc526b8ad6d2','2027-01-20','',NULL,'2026-12-22T00:50:25.043166Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-649b-7357-95f6-70ca06169456','2027-02-05','',NULL,'2026-12-22T00:50:25.051790Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-64a1-75d8-bc87-2ff7f3fbc75b','2027-02-10','',NULL,'2026-12-22T00:50:25.057761Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-64ad-7304-a735-4504130d5775','2027-02-20','',NULL,'2026-12-22T00:50:25.069423Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-64b5-7700-9cf1-5facec0bf0e9','2027-03-05','',NULL,'2026-12-22T00:50:25.077893Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-64bd-7113-a8f8-9c776c2a28e2','2027-03-12','',NULL,'2026-12-22T00:50:25.085197Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-64c6-7019-ac17-c8514072b70e','2027-03-15','',NULL,'2026-12-22T00:50:25.094447Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-64cd-705a-a42a-24f5c256a544','2027-03-20','',NULL,'2026-12-22T00:50:25.101302Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-64d3-7323-9468-b488cfc0a26d','2027-03-25','',NULL,'2026-12-22T00:50:25.107267Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-64db-70eb-87cb-841d8ada6904','2027-03-26','',NULL,'2026-12-22T00:50:25.115232Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-64e3-73f2-9723-e653e73696b4','2027-03-28','',NULL,'2026-12-22T00:50:25.123874Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-64f1-76c6-8801-b8c01d0477e5','2027-02-15','Reversal of 01a29b3a-6493-7018-abbb-dc526b8ad6d2','01a29b3a-6493-7018-abbb-dc526b8ad6d2','2026-12-22T00:50:25.137039Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-6504-708c-b145-9ec4c9676fb2','2027-04-02','',NULL,'2026-12-22T00:50:25.156593Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-650b-77a1-9613-995a97c499d0','2027-04-05','',NULL,'2026-12-22T00:50:25.163694Z');
INSERT INTO "journal_entries" VALUES('01a29b3a-6514-7101-b803-1cc932a69262','2027-04-05','Reversal of 01a29b3a-650b-77a1-9613-995a97c499d0','01a29b3a-650b-77a1-9613-995a97c499d0','2026-12-22T00:50:25.172982Z');
CREATE TABLE journal_lines (
    entry_id TEXT NOT NULL REFERENCES journal_entries (id),
    line_no INTEGER NOT NULL,
    account_kind TEXT NOT NULL CHECK (account_kind IN ('system', 'money')),
    account_key TEXT NOT NULL,
    debit INTEGER NOT NULL CHECK (debit >= 0),
    credit INTEGER NOT NULL CHECK (credit >= 0),
    category_id TEXT,
    PRIMARY KEY (entry_id, line_no)
);
INSERT INTO "journal_lines" VALUES('01a29b3a-6476-740f-a526-ffa622c27cca',0,'money','01a29b3a-646c-7743-993f-085bc812ed6a',100000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6476-740f-a526-ffa622c27cca',1,'money','01a29b3a-6470-731e-9d4f-37b426533a71',500000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6476-740f-a526-ffa622c27cca',2,'system','inventory',1600000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6476-740f-a526-ffa622c27cca',3,'system','accounts_receivable',116000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6476-740f-a526-ffa622c27cca',4,'system','vat_output_pending',0,16000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6476-740f-a526-ffa622c27cca',5,'system','opening_balance_equity',0,2300000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-647d-76d7-9026-213059d04814',0,'system','fixed_assets',1200000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-647d-76d7-9026-213059d04814',1,'system','vat_input_pending',192000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-647d-76d7-9026-213059d04814',2,'system','accounts_payable',0,1392000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6485-71c1-89ca-2e08b0a5febf',0,'system','inventory',175000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6485-71c1-89ca-2e08b0a5febf',1,'system','vat_input_pending',28000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6485-71c1-89ca-2e08b0a5febf',2,'system','accounts_payable',0,203000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-648c-76d5-bde8-dd9705440e70',0,'system','revenue',0,100000,'01a29b3a-6430-75dd-aa24-d17ea0632627');
INSERT INTO "journal_lines" VALUES('01a29b3a-648c-76d5-bde8-dd9705440e70',1,'system','cost_of_sales',50000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-648c-76d5-bde8-dd9705440e70',2,'system','inventory',0,50000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-648c-76d5-bde8-dd9705440e70',3,'system','vat_output_pending',0,16000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-648c-76d5-bde8-dd9705440e70',4,'system','accounts_receivable',116000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-648c-76d5-bde8-dd9705440e70',5,'money','01a29b3a-646c-7743-993f-085bc812ed6a',116000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-648c-76d5-bde8-dd9705440e70',6,'system','accounts_receivable',0,116000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-648c-76d5-bde8-dd9705440e70',7,'system','vat_output_pending',16000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-648c-76d5-bde8-dd9705440e70',8,'system','vat_output_collected',0,16000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6493-7018-abbb-dc526b8ad6d2',0,'system','revenue',0,300000,'01a29b3a-6430-75dd-aa24-d17f512638c1');
INSERT INTO "journal_lines" VALUES('01a29b3a-6493-7018-abbb-dc526b8ad6d2',1,'system','vat_output_pending',0,48000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6493-7018-abbb-dc526b8ad6d2',2,'system','accounts_receivable',348000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-649b-7357-95f6-70ca06169456',0,'money','01a29b3a-646c-7743-993f-085bc812ed6a',0,20300,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-649b-7357-95f6-70ca06169456',1,'system','accounts_payable',203000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-649b-7357-95f6-70ca06169456',2,'system','fx_gain',0,182700,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-649b-7357-95f6-70ca06169456',3,'system','vat_input_pending',0,28000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-649b-7357-95f6-70ca06169456',4,'system','vat_input_paid',28000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64a1-75d8-bc87-2ff7f3fbc75b',0,'system','revenue',0,2500000,'01a29b3a-6430-75dd-aa24-d17ea0632627');
INSERT INTO "journal_lines" VALUES('01a29b3a-64a1-75d8-bc87-2ff7f3fbc75b',1,'system','cost_of_sales',1500000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64a1-75d8-bc87-2ff7f3fbc75b',2,'system','inventory',0,1500000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64a1-75d8-bc87-2ff7f3fbc75b',3,'system','vat_output_pending',0,400000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64a1-75d8-bc87-2ff7f3fbc75b',4,'system','accounts_receivable',2900000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64ad-7304-a735-4504130d5775',0,'money','01a29b3a-6470-731e-9d4f-37b426533a71',1160000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64ad-7304-a735-4504130d5775',1,'system','accounts_receivable',0,1160000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64ad-7304-a735-4504130d5775',2,'system','vat_output_pending',160000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64ad-7304-a735-4504130d5775',3,'system','vat_output_collected',0,160000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64b5-7700-9cf1-5facec0bf0e9',0,'system','revenue',0,200000,'01a29b3a-6430-75dd-aa24-d17ea0632627');
INSERT INTO "journal_lines" VALUES('01a29b3a-64b5-7700-9cf1-5facec0bf0e9',1,'system','cost_of_sales',137500,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64b5-7700-9cf1-5facec0bf0e9',2,'system','inventory',0,137500,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64b5-7700-9cf1-5facec0bf0e9',3,'system','vat_output_pending',0,32000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64b5-7700-9cf1-5facec0bf0e9',4,'system','accounts_receivable',232000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64b5-7700-9cf1-5facec0bf0e9',5,'money','01a29b3a-646c-7743-993f-085bc812ed6a',232000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64b5-7700-9cf1-5facec0bf0e9',6,'system','accounts_receivable',0,232000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64b5-7700-9cf1-5facec0bf0e9',7,'system','vat_output_pending',32000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64b5-7700-9cf1-5facec0bf0e9',8,'system','vat_output_collected',0,32000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64bd-7113-a8f8-9c776c2a28e2',0,'system','revenue',0,100000,'01a29b3a-6430-75dd-aa24-d17f512638c1');
INSERT INTO "journal_lines" VALUES('01a29b3a-64bd-7113-a8f8-9c776c2a28e2',1,'system','vat_output_pending',0,16000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64bd-7113-a8f8-9c776c2a28e2',2,'system','accounts_receivable',116000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64bd-7113-a8f8-9c776c2a28e2',3,'money','01a29b3a-646c-7743-993f-085bc812ed6a',116000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64bd-7113-a8f8-9c776c2a28e2',4,'system','accounts_receivable',0,116000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64bd-7113-a8f8-9c776c2a28e2',5,'system','vat_output_pending',16000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64bd-7113-a8f8-9c776c2a28e2',6,'system','vat_output_collected',0,16000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64c6-7019-ac17-c8514072b70e',0,'system','revenue',20000,0,'01a29b3a-6430-75dd-aa24-d17ea0632627');
INSERT INTO "journal_lines" VALUES('01a29b3a-64c6-7019-ac17-c8514072b70e',1,'system','inventory',13750,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64c6-7019-ac17-c8514072b70e',2,'system','cost_of_sales',0,13750,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64c6-7019-ac17-c8514072b70e',3,'system','vat_output_collected',3200,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64c6-7019-ac17-c8514072b70e',4,'money','01a29b3a-646c-7743-993f-085bc812ed6a',0,23200,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64cd-705a-a42a-24f5c256a544',0,'system','shrinkage',8750,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64cd-705a-a42a-24f5c256a544',1,'system','inventory',0,8750,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64d3-7323-9468-b488cfc0a26d',0,'system','operating_expenses',500000,0,'01a29b3a-6430-75dd-aa24-d181ea656038');
INSERT INTO "journal_lines" VALUES('01a29b3a-64d3-7323-9468-b488cfc0a26d',1,'system','vat_input_pending',80000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64d3-7323-9468-b488cfc0a26d',2,'system','accounts_payable',0,580000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64d3-7323-9468-b488cfc0a26d',3,'money','01a29b3a-646c-7743-993f-085bc812ed6a',0,580000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64d3-7323-9468-b488cfc0a26d',4,'system','accounts_payable',580000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64d3-7323-9468-b488cfc0a26d',5,'system','vat_input_pending',0,80000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64d3-7323-9468-b488cfc0a26d',6,'system','vat_input_paid',80000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64db-70eb-87cb-841d8ada6904',0,'system','inventory',10000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64db-70eb-87cb-841d8ada6904',1,'system','vat_input_pending',1600,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64db-70eb-87cb-841d8ada6904',2,'system','accounts_payable',0,11600,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64e3-73f2-9723-e653e73696b4',0,'system','inventory',0,500,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64e3-73f2-9723-e653e73696b4',1,'system','accounts_payable',580,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64e3-73f2-9723-e653e73696b4',2,'system','vat_input_pending',0,80,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64f1-76c6-8801-b8c01d0477e5',0,'system','revenue',300000,0,'01a29b3a-6430-75dd-aa24-d17f512638c1');
INSERT INTO "journal_lines" VALUES('01a29b3a-64f1-76c6-8801-b8c01d0477e5',1,'system','vat_output_pending',48000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-64f1-76c6-8801-b8c01d0477e5',2,'system','accounts_receivable',0,348000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6504-708c-b145-9ec4c9676fb2',0,'system','revenue',2500000,0,'01a29b3a-6430-75dd-aa24-d17ea0632627');
INSERT INTO "journal_lines" VALUES('01a29b3a-6504-708c-b145-9ec4c9676fb2',1,'system','inventory',1500000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6504-708c-b145-9ec4c9676fb2',2,'system','cost_of_sales',0,1500000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6504-708c-b145-9ec4c9676fb2',3,'system','accounts_receivable',0,1740000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6504-708c-b145-9ec4c9676fb2',4,'system','vat_output_pending',240000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6504-708c-b145-9ec4c9676fb2',5,'system','vat_output_collected',160000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6504-708c-b145-9ec4c9676fb2',6,'money','01a29b3a-646c-7743-993f-085bc812ed6a',0,1160000,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-650b-77a1-9613-995a97c499d0',0,'system','revenue',0,10000,'01a29b3a-6430-75dd-aa24-d17ea0632627');
INSERT INTO "journal_lines" VALUES('01a29b3a-650b-77a1-9613-995a97c499d0',1,'system','cost_of_sales',8750,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-650b-77a1-9613-995a97c499d0',2,'system','inventory',0,8750,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-650b-77a1-9613-995a97c499d0',3,'system','vat_output_pending',0,1600,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-650b-77a1-9613-995a97c499d0',4,'system','accounts_receivable',11600,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-650b-77a1-9613-995a97c499d0',5,'money','01a29b3a-646c-7743-993f-085bc812ed6a',11600,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-650b-77a1-9613-995a97c499d0',6,'system','accounts_receivable',0,11600,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-650b-77a1-9613-995a97c499d0',7,'system','vat_output_pending',1600,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-650b-77a1-9613-995a97c499d0',8,'system','vat_output_collected',0,1600,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6514-7101-b803-1cc932a69262',0,'system','revenue',10000,0,'01a29b3a-6430-75dd-aa24-d17ea0632627');
INSERT INTO "journal_lines" VALUES('01a29b3a-6514-7101-b803-1cc932a69262',1,'system','cost_of_sales',0,8750,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6514-7101-b803-1cc932a69262',2,'system','inventory',8750,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6514-7101-b803-1cc932a69262',3,'system','vat_output_pending',1600,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6514-7101-b803-1cc932a69262',4,'system','accounts_receivable',0,11600,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6514-7101-b803-1cc932a69262',5,'money','01a29b3a-646c-7743-993f-085bc812ed6a',0,11600,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6514-7101-b803-1cc932a69262',6,'system','accounts_receivable',11600,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6514-7101-b803-1cc932a69262',7,'system','vat_output_pending',0,1600,NULL);
INSERT INTO "journal_lines" VALUES('01a29b3a-6514-7101-b803-1cc932a69262',8,'system','vat_output_collected',1600,0,NULL);
CREATE TABLE money_accounts (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN ('cash', 'bank', 'card', 'other')),
    currency TEXT NOT NULL,
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    created_at TEXT NOT NULL
);
INSERT INTO "money_accounts" VALUES('01a29b3a-646c-7743-993f-085bc812ed6a','Banco','bank','MXN',1,'2026-12-22T00:50:25.004638Z');
INSERT INTO "money_accounts" VALUES('01a29b3a-6470-731e-9d4f-37b426533a71','Caja','cash','MXN',1,'2026-12-22T00:50:25.008813Z');
CREATE TABLE money_movements (
    id TEXT PRIMARY KEY NOT NULL,
    operation_id TEXT NOT NULL REFERENCES operations (id),
    account_id TEXT NOT NULL REFERENCES money_accounts (id),
    amount INTEGER NOT NULL,
    amount_base INTEGER NOT NULL
);
INSERT INTO "money_movements" VALUES('01a29b3a-6477-7478-8860-c38f917d1c42','01a29b3a-6476-740f-a526-ffa583f215a6','01a29b3a-646c-7743-993f-085bc812ed6a',100000,100000);
INSERT INTO "money_movements" VALUES('01a29b3a-6477-7478-8860-c390598f9699','01a29b3a-6476-740f-a526-ffa583f215a6','01a29b3a-6470-731e-9d4f-37b426533a71',500000,500000);
INSERT INTO "money_movements" VALUES('01a29b3a-648c-76d5-bde8-dd992832d22f','01a29b3a-648b-7471-afa1-82bb97ecb51a','01a29b3a-646c-7743-993f-085bc812ed6a',116000,116000);
INSERT INTO "money_movements" VALUES('01a29b3a-649c-732d-bcf2-bc4a942c21ce','01a29b3a-649b-7357-95f6-70c91412a449','01a29b3a-646c-7743-993f-085bc812ed6a',-20300,-20300);
INSERT INTO "money_movements" VALUES('01a29b3a-64ad-7304-a735-450683523867','01a29b3a-64ad-7304-a735-450351ab8323','01a29b3a-6470-731e-9d4f-37b426533a71',1160000,1160000);
INSERT INTO "money_movements" VALUES('01a29b3a-64b6-75ee-a44c-27c8b246aa89','01a29b3a-64b5-7700-9cf1-5faa598e8c05','01a29b3a-646c-7743-993f-085bc812ed6a',232000,232000);
INSERT INTO "money_movements" VALUES('01a29b3a-64bd-7113-a8f8-9c79a32c6760','01a29b3a-64bd-7113-a8f8-9c7584ac0288','01a29b3a-646c-7743-993f-085bc812ed6a',116000,116000);
INSERT INTO "money_movements" VALUES('01a29b3a-64c7-776c-803d-d66cf779bd56','01a29b3a-64c6-7019-ac17-c85089696e94','01a29b3a-646c-7743-993f-085bc812ed6a',-23200,-23200);
INSERT INTO "money_movements" VALUES('01a29b3a-64d3-7323-9468-b48ac53aa98a','01a29b3a-64d3-7323-9468-b4863f4904d9','01a29b3a-646c-7743-993f-085bc812ed6a',-580000,-580000);
INSERT INTO "money_movements" VALUES('01a29b3a-6505-7364-87a3-9542f2311833','01a29b3a-6504-708c-b145-9ec3201dceda','01a29b3a-646c-7743-993f-085bc812ed6a',-1160000,-1160000);
INSERT INTO "money_movements" VALUES('01a29b3a-650c-7076-8755-e9a7cbddaab4','01a29b3a-650b-77a1-9613-9958c7c1954c','01a29b3a-646c-7743-993f-085bc812ed6a',11600,11600);
INSERT INTO "money_movements" VALUES('01a29b3a-6515-72f2-bf0f-8a1f26f41c07','01a29b3a-6514-7101-b803-1cca63f7422c','01a29b3a-646c-7743-993f-085bc812ed6a',-11600,-11600);
CREATE TABLE open_items (
    id TEXT PRIMARY KEY NOT NULL,
    operation_id TEXT NOT NULL REFERENCES operations (id),
    kind TEXT NOT NULL CHECK (kind IN ('receivable', 'payable')),
    contact_id TEXT REFERENCES contacts (id),
    currency TEXT NOT NULL,
    due_date TEXT,
    original INTEGER NOT NULL CHECK (original > 0),
    outstanding INTEGER NOT NULL CHECK (outstanding >= 0 AND outstanding <= original),
    outstanding_base INTEGER NOT NULL,
    vat_pending_base INTEGER NOT NULL,
    active INTEGER NOT NULL CHECK (active IN (0, 1))
, original_base INTEGER NOT NULL DEFAULT 0, original_vat_pending_base INTEGER NOT NULL DEFAULT 0);
INSERT INTO "open_items" VALUES('01a29b3a-6477-7478-8860-c38e02f548e6','01a29b3a-6476-740f-a526-ffa583f215a6','receivable','01a29b3a-6464-70d9-988c-ae8eb8898df3','MXN','2027-01-31',116000,116000,116000,16000,1,116000,16000);
INSERT INTO "open_items" VALUES('01a29b3a-647d-76d7-9026-212fdba2ef22','01a29b3a-647d-76d7-9026-212dbd5f613b','payable','01a29b3a-6468-744c-a790-3aa5622e0f58','MXN',NULL,1392000,1392000,1392000,192000,1,1392000,192000);
INSERT INTO "open_items" VALUES('01a29b3a-6485-71c1-89ca-2e073b631ad5','01a29b3a-6485-71c1-89ca-2e06b8cd607c','payable','01a29b3a-6468-744c-a790-3aa5622e0f58','USD',NULL,11600,0,0,0,1,203000,28000);
INSERT INTO "open_items" VALUES('01a29b3a-648b-7471-afa1-82bcd31a7330','01a29b3a-648b-7471-afa1-82bb97ecb51a','receivable','01a29b3a-6464-70d9-988c-ae8eb8898df3','MXN',NULL,116000,0,0,0,1,116000,16000);
INSERT INTO "open_items" VALUES('01a29b3a-6493-7018-abbb-dc51b464b869','01a29b3a-6493-7018-abbb-dc504a88d697','receivable','01a29b3a-6464-70d9-988c-ae8eb8898df3','MXN',NULL,348000,0,0,0,0,348000,48000);
INSERT INTO "open_items" VALUES('01a29b3a-64a1-75d8-bc87-2ff67ba8581d','01a29b3a-64a1-75d8-bc87-2ff555321708','receivable','01a29b3a-6464-70d9-988c-ae8eb8898df3','MXN',NULL,2900000,0,0,0,1,2900000,400000);
INSERT INTO "open_items" VALUES('01a29b3a-64b5-7700-9cf1-5fab0848a1f9','01a29b3a-64b5-7700-9cf1-5faa598e8c05','receivable','01a29b3a-6464-70d9-988c-ae8eb8898df3','MXN',NULL,232000,0,0,0,1,232000,32000);
INSERT INTO "open_items" VALUES('01a29b3a-64bd-7113-a8f8-9c7625c82dd4','01a29b3a-64bd-7113-a8f8-9c7584ac0288','receivable',NULL,'MXN',NULL,116000,0,0,0,1,116000,16000);
INSERT INTO "open_items" VALUES('01a29b3a-64d3-7323-9468-b48786e963b9','01a29b3a-64d3-7323-9468-b4863f4904d9','payable',NULL,'MXN',NULL,580000,0,0,0,1,580000,80000);
INSERT INTO "open_items" VALUES('01a29b3a-64db-70eb-87cb-841c35833ed8','01a29b3a-64db-70eb-87cb-841b770d7162','payable','01a29b3a-6468-744c-a790-3aa5622e0f58','MXN',NULL,11600,11020,11020,1520,1,11600,1600);
INSERT INTO "open_items" VALUES('01a29b3a-650b-77a1-9613-995943779071','01a29b3a-650b-77a1-9613-9958c7c1954c','receivable',NULL,'MXN',NULL,11600,0,0,0,0,11600,1600);
CREATE TABLE operation_lines (
    operation_id TEXT NOT NULL REFERENCES operations (id),
    line_no INTEGER NOT NULL,
    product_id TEXT REFERENCES products (id),
    category_id TEXT REFERENCES categories (id),
    fixed_asset_id TEXT,
    description TEXT NOT NULL,
    quantity INTEGER,
    unit_price INTEGER,
    subtotal INTEGER NOT NULL,
    tax_kind TEXT NOT NULL CHECK (tax_kind IN ('rate', 'exempt')),
    tax_bp INTEGER,
    tax INTEGER NOT NULL,
    total INTEGER NOT NULL,
    subtotal_base INTEGER NOT NULL,
    tax_base INTEGER NOT NULL,
    cost_base INTEGER NOT NULL DEFAULT 0,
    source_operation_id TEXT,
    source_line_no INTEGER, adjustment_kind TEXT
    CHECK (adjustment_kind IN ('shrinkage', 'count')),
    PRIMARY KEY (operation_id, line_no),
    CHECK ((source_operation_id IS NULL) = (source_line_no IS NULL)),
    FOREIGN KEY (source_operation_id, source_line_no) REFERENCES operation_lines (operation_id, line_no)
);
INSERT INTO "operation_lines" VALUES('01a29b3a-6476-740f-a526-ffa583f215a6',0,'01a29b3a-6459-75a2-bf89-27913d9fe7b2',NULL,NULL,'Laptop',1000,NULL,1500000,'exempt',NULL,0,1500000,1500000,0,0,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-6476-740f-a526-ffa583f215a6',1,'01a29b3a-645d-7474-af75-1d53dec7a5a8',NULL,NULL,'Cable',100000,NULL,100000,'exempt',NULL,0,100000,100000,0,0,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-647d-76d7-9026-212dbd5f613b',0,NULL,NULL,'01a29b3a-647d-76d7-9026-212eb6b78868','Office computer',NULL,NULL,1200000,'rate',1600,192000,1392000,1200000,192000,0,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-6485-71c1-89ca-2e06b8cd607c',0,'01a29b3a-645d-7474-af75-1d53dec7a5a8',NULL,NULL,'Cable',100000,100,10000,'rate',1600,1600,11600,175000,28000,0,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-648b-7471-afa1-82bb97ecb51a',0,'01a29b3a-645d-7474-af75-1d53dec7a5a8','01a29b3a-6430-75dd-aa24-d17ea0632627',NULL,'Cable',50000,2000,100000,'rate',1600,16000,116000,100000,16000,50000,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-6493-7018-abbb-dc504a88d697',0,'01a29b3a-6460-73c0-a23f-e1d27ffe08a6','01a29b3a-6430-75dd-aa24-d17f512638c1',NULL,'Repair',1000,300000,300000,'rate',1600,48000,348000,300000,48000,0,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-64a1-75d8-bc87-2ff555321708',0,'01a29b3a-6459-75a2-bf89-27913d9fe7b2','01a29b3a-6430-75dd-aa24-d17ea0632627',NULL,'Laptop',1000,2500000,2500000,'rate',1600,400000,2900000,2500000,400000,1500000,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-64b5-7700-9cf1-5faa598e8c05',0,'01a29b3a-645d-7474-af75-1d53dec7a5a8','01a29b3a-6430-75dd-aa24-d17ea0632627',NULL,'Cable',100000,2000,200000,'rate',1600,32000,232000,200000,32000,137500,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-64bd-7113-a8f8-9c7584ac0288',0,'01a29b3a-6460-73c0-a23f-e1d27ffe08a6','01a29b3a-6430-75dd-aa24-d17f512638c1',NULL,'Repair',1000,100000,100000,'rate',1600,16000,116000,100000,16000,0,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-64c6-7019-ac17-c85089696e94',0,'01a29b3a-645d-7474-af75-1d53dec7a5a8','01a29b3a-6430-75dd-aa24-d17ea0632627',NULL,'Cable',10000,2000,20000,'rate',1600,3200,23200,20000,3200,13750,'01a29b3a-64b5-7700-9cf1-5faa598e8c05',0,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-64cd-705a-a42a-24f4921d83fb',0,'01a29b3a-645d-7474-af75-1d53dec7a5a8',NULL,NULL,'Cable',5000,NULL,0,'exempt',NULL,0,0,0,0,8750,NULL,NULL,'shrinkage');
INSERT INTO "operation_lines" VALUES('01a29b3a-64d3-7323-9468-b4863f4904d9',0,NULL,'01a29b3a-6430-75dd-aa24-d181ea656038',NULL,'March rent',NULL,NULL,500000,'rate',1600,80000,580000,500000,80000,0,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-64db-70eb-87cb-841b770d7162',0,'01a29b3a-645d-7474-af75-1d53dec7a5a8',NULL,NULL,'Cable',10000,1000,10000,'rate',1600,1600,11600,10000,1600,0,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-64e3-73f2-9723-e652c4fabb40',0,'01a29b3a-645d-7474-af75-1d53dec7a5a8',NULL,NULL,'Cable',NULL,NULL,500,'rate',1600,80,580,500,80,0,'01a29b3a-64db-70eb-87cb-841b770d7162',0,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-6504-708c-b145-9ec3201dceda',0,'01a29b3a-6459-75a2-bf89-27913d9fe7b2','01a29b3a-6430-75dd-aa24-d17ea0632627',NULL,'Laptop',1000,2500000,2500000,'rate',1600,400000,2900000,2500000,400000,1500000,'01a29b3a-64a1-75d8-bc87-2ff555321708',0,NULL);
INSERT INTO "operation_lines" VALUES('01a29b3a-650b-77a1-9613-9958c7c1954c',0,'01a29b3a-645d-7474-af75-1d53dec7a5a8','01a29b3a-6430-75dd-aa24-d17ea0632627',NULL,'Cable',5000,2000,10000,'rate',1600,1600,11600,10000,1600,8750,NULL,NULL,NULL);
CREATE TABLE operations (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('opening', 'purchase', 'sale', 'expense', 'collection', 'payment',
        'transfer', 'owner_contribution', 'owner_withdrawal', 'inventory_adjustment', 'customer_return',
        'supplier_return', 'sale_discount', 'purchase_discount', 'asset_purchase', 'asset_disposal',
        'depreciation', 'cancellation')),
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
INSERT INTO "operations" VALUES('01a29b3a-6476-740f-a526-ffa583f215a6','opening','2026-12-31',NULL,'MXN',NULL,'','active',NULL,NULL,'01a29b3a-6476-740f-a526-ffa622c27cca','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.014329Z');
INSERT INTO "operations" VALUES('01a29b3a-647d-76d7-9026-212dbd5f613b','asset_purchase','2027-01-08','01a29b3a-6468-744c-a790-3aa5622e0f58','MXN',NULL,'','active',NULL,NULL,'01a29b3a-647d-76d7-9026-213059d04814','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.021371Z');
INSERT INTO "operations" VALUES('01a29b3a-6485-71c1-89ca-2e06b8cd607c','purchase','2027-01-10','01a29b3a-6468-744c-a790-3aa5622e0f58','USD',17500000,'','active',NULL,NULL,'01a29b3a-6485-71c1-89ca-2e08b0a5febf','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.029184Z');
INSERT INTO "operations" VALUES('01a29b3a-648b-7471-afa1-82bb97ecb51a','sale','2027-01-15','01a29b3a-6464-70d9-988c-ae8eb8898df3','MXN',NULL,'','active',NULL,NULL,'01a29b3a-648c-76d5-bde8-dd9705440e70','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.035943Z');
INSERT INTO "operations" VALUES('01a29b3a-6493-7018-abbb-dc504a88d697','sale','2027-01-20','01a29b3a-6464-70d9-988c-ae8eb8898df3','MXN',NULL,'','cancelled',NULL,NULL,'01a29b3a-6493-7018-abbb-dc526b8ad6d2','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.043152Z');
INSERT INTO "operations" VALUES('01a29b3a-649b-7357-95f6-70c91412a449','payment','2027-02-05','01a29b3a-6468-744c-a790-3aa5622e0f58','MXN',NULL,'','active',NULL,NULL,'01a29b3a-649b-7357-95f6-70ca06169456','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.051782Z');
INSERT INTO "operations" VALUES('01a29b3a-64a1-75d8-bc87-2ff555321708','sale','2027-02-10','01a29b3a-6464-70d9-988c-ae8eb8898df3','MXN',NULL,'','active',NULL,NULL,'01a29b3a-64a1-75d8-bc87-2ff7f3fbc75b','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.057733Z');
INSERT INTO "operations" VALUES('01a29b3a-64ad-7304-a735-450351ab8323','collection','2027-02-20','01a29b3a-6464-70d9-988c-ae8eb8898df3','MXN',NULL,'','active',NULL,NULL,'01a29b3a-64ad-7304-a735-4504130d5775','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.069413Z');
INSERT INTO "operations" VALUES('01a29b3a-64b5-7700-9cf1-5faa598e8c05','sale','2027-03-05','01a29b3a-6464-70d9-988c-ae8eb8898df3','MXN',NULL,'','active',NULL,NULL,'01a29b3a-64b5-7700-9cf1-5facec0bf0e9','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.077847Z');
INSERT INTO "operations" VALUES('01a29b3a-64bd-7113-a8f8-9c7584ac0288','sale','2027-03-12',NULL,'MXN',NULL,'','active',NULL,NULL,'01a29b3a-64bd-7113-a8f8-9c776c2a28e2','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.085172Z');
INSERT INTO "operations" VALUES('01a29b3a-64c6-7019-ac17-c85089696e94','customer_return','2027-03-15','01a29b3a-6464-70d9-988c-ae8eb8898df3','MXN',NULL,'','active','01a29b3a-64b5-7700-9cf1-5faa598e8c05',NULL,'01a29b3a-64c6-7019-ac17-c8514072b70e','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.094425Z');
INSERT INTO "operations" VALUES('01a29b3a-64cd-705a-a42a-24f4921d83fb','inventory_adjustment','2027-03-20',NULL,'MXN',NULL,'','active',NULL,NULL,'01a29b3a-64cd-705a-a42a-24f5c256a544','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.101283Z');
INSERT INTO "operations" VALUES('01a29b3a-64d3-7323-9468-b4863f4904d9','expense','2027-03-25',NULL,'MXN',NULL,'','active',NULL,NULL,'01a29b3a-64d3-7323-9468-b488cfc0a26d','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.107233Z');
INSERT INTO "operations" VALUES('01a29b3a-64db-70eb-87cb-841b770d7162','purchase','2027-03-26','01a29b3a-6468-744c-a790-3aa5622e0f58','MXN',NULL,'','active',NULL,NULL,'01a29b3a-64db-70eb-87cb-841d8ada6904','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.115220Z');
INSERT INTO "operations" VALUES('01a29b3a-64e3-73f2-9723-e652c4fabb40','purchase_discount','2027-03-28','01a29b3a-6468-744c-a790-3aa5622e0f58','MXN',NULL,'','active','01a29b3a-64db-70eb-87cb-841b770d7162',NULL,'01a29b3a-64e3-73f2-9723-e653e73696b4','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.123850Z');
INSERT INTO "operations" VALUES('01a29b3a-64f1-76c6-8801-b8c11766a4ce','cancellation','2027-02-15','01a29b3a-6464-70d9-988c-ae8eb8898df3','MXN',NULL,'','active',NULL,'01a29b3a-6493-7018-abbb-dc504a88d697','01a29b3a-64f1-76c6-8801-b8c01d0477e5','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.137033Z');
INSERT INTO "operations" VALUES('01a29b3a-6504-708c-b145-9ec3201dceda','customer_return','2027-04-02','01a29b3a-6464-70d9-988c-ae8eb8898df3','MXN',NULL,'','active','01a29b3a-64a1-75d8-bc87-2ff555321708',NULL,'01a29b3a-6504-708c-b145-9ec4c9676fb2','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.156557Z');
INSERT INTO "operations" VALUES('01a29b3a-650b-77a1-9613-9958c7c1954c','sale','2027-04-05',NULL,'MXN',NULL,'','cancelled',NULL,NULL,'01a29b3a-650b-77a1-9613-995a97c499d0','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.163658Z');
INSERT INTO "operations" VALUES('01a29b3a-6514-7101-b803-1cca63f7422c','cancellation','2027-04-05',NULL,'MXN',NULL,'','active',NULL,'01a29b3a-650b-77a1-9613-9958c7c1954c','01a29b3a-6514-7101-b803-1cc932a69262','01a29b3a-6430-75dd-aa24-d17d241ef508','2026-12-22T00:50:25.172976Z');
CREATE TABLE products (
    id TEXT PRIMARY KEY NOT NULL,
    sku TEXT UNIQUE,
    name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('resale', 'raw_material', 'finished_good', 'service')),
    serial_tracked INTEGER NOT NULL CHECK (serial_tracked IN (0, 1)),
    unit TEXT NOT NULL,
    revenue_category_id TEXT REFERENCES categories (id),
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    created_at TEXT NOT NULL, sku_key TEXT, name_key TEXT,
    CHECK (NOT (kind = 'service' AND serial_tracked = 1))
);
INSERT INTO "products" VALUES('01a29b3a-6459-75a2-bf89-27913d9fe7b2',NULL,'Laptop','resale',1,'pza','01a29b3a-6430-75dd-aa24-d17ea0632627',1,'2026-12-22T00:50:24.985147Z',NULL,'laptop');
INSERT INTO "products" VALUES('01a29b3a-645d-7474-af75-1d53dec7a5a8',NULL,'Cable','resale',0,'m','01a29b3a-6430-75dd-aa24-d17ea0632627',1,'2026-12-22T00:50:24.989044Z',NULL,'cable');
INSERT INTO "products" VALUES('01a29b3a-6460-73c0-a23f-e1d27ffe08a6',NULL,'Repair','service',0,'hr','01a29b3a-6430-75dd-aa24-d17f512638c1',1,'2026-12-22T00:50:24.992895Z',NULL,'repair');
CREATE TABLE serial_items (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products (id),
    serial TEXT NOT NULL,
    cost INTEGER NOT NULL CHECK (cost >= 0),
    status TEXT NOT NULL CHECK (status IN ('in_stock', 'sold', 'returned', 'written_off', 'cancelled'))
);
INSERT INTO "serial_items" VALUES('01a29b3a-6476-740f-a526-ffa7ba22b38b','01a29b3a-6459-75a2-bf89-27913d9fe7b2','LT-1',1500000,'in_stock');
CREATE TABLE serial_movements (
    serial_item_id TEXT NOT NULL REFERENCES serial_items (id),
    operation_id TEXT NOT NULL REFERENCES operations (id),
    line_no INTEGER NOT NULL,
    direction TEXT NOT NULL CHECK (direction IN ('in', 'out')),
    cost INTEGER NOT NULL,
    PRIMARY KEY (serial_item_id, operation_id)
);
INSERT INTO "serial_movements" VALUES('01a29b3a-6476-740f-a526-ffa7ba22b38b','01a29b3a-6476-740f-a526-ffa583f215a6',0,'in',1500000);
INSERT INTO "serial_movements" VALUES('01a29b3a-6476-740f-a526-ffa7ba22b38b','01a29b3a-64a1-75d8-bc87-2ff555321708',0,'out',1500000);
INSERT INTO "serial_movements" VALUES('01a29b3a-6476-740f-a526-ffa7ba22b38b','01a29b3a-6504-708c-b145-9ec3201dceda',0,'in',1500000);
CREATE TABLE sessions (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users (id),
    token_hash BLOB NOT NULL UNIQUE,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    revoked_at TEXT,
    user_agent TEXT
);
CREATE TABLE settings (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    business_name TEXT NOT NULL,
    base_currency TEXT NOT NULL
, closed_through TEXT, serial_threshold INTEGER, fiscal_year_start_month INTEGER NOT NULL DEFAULT 1
    CHECK (fiscal_year_start_month BETWEEN 1 AND 12), tax_regime TEXT NOT NULL DEFAULT 'none'
    CHECK (tax_regime IN ('none', 'resico_pf', 'actividad_empresarial', 'persona_moral_general', 'custom')), isr_rate_bp INTEGER
    CHECK (isr_rate_bp BETWEEN 1 AND 10000), isr_basis TEXT
    CHECK (isr_basis IN ('income', 'operating_profit')), report_language TEXT NOT NULL DEFAULT 'es'
    CHECK (report_language IN ('es', 'en')), vat_rates_bp TEXT NOT NULL DEFAULT '1600,800,0');
INSERT INTO "settings" VALUES(1,'Acme Supplies','MXN','2027-01-31',5000000,1,'resico_pf',NULL,NULL,'es','1600,800,0');
CREATE TABLE settlements (
    id TEXT PRIMARY KEY NOT NULL,
    operation_id TEXT NOT NULL REFERENCES operations (id),
    open_item_id TEXT NOT NULL REFERENCES open_items (id),
    amount INTEGER NOT NULL CHECK (amount > 0),
    carrying_base INTEGER NOT NULL,
    paid_base INTEGER NOT NULL,
    vat_base INTEGER NOT NULL
);
INSERT INTO "settlements" VALUES('01a29b3a-648c-76d5-bde8-dd983821c691','01a29b3a-648b-7471-afa1-82bb97ecb51a','01a29b3a-648b-7471-afa1-82bcd31a7330',116000,116000,116000,16000);
INSERT INTO "settlements" VALUES('01a29b3a-649c-732d-bcf2-bc49d5cfcea2','01a29b3a-649b-7357-95f6-70c91412a449','01a29b3a-6485-71c1-89ca-2e073b631ad5',11600,203000,20300,28000);
INSERT INTO "settlements" VALUES('01a29b3a-64ad-7304-a735-45056423a586','01a29b3a-64ad-7304-a735-450351ab8323','01a29b3a-64a1-75d8-bc87-2ff67ba8581d',1160000,1160000,1160000,160000);
INSERT INTO "settlements" VALUES('01a29b3a-64b6-75ee-a44c-27c78a8e7fcd','01a29b3a-64b5-7700-9cf1-5faa598e8c05','01a29b3a-64b5-7700-9cf1-5fab0848a1f9',232000,232000,232000,32000);
INSERT INTO "settlements" VALUES('01a29b3a-64bd-7113-a8f8-9c782450e482','01a29b3a-64bd-7113-a8f8-9c7584ac0288','01a29b3a-64bd-7113-a8f8-9c7625c82dd4',116000,116000,116000,16000);
INSERT INTO "settlements" VALUES('01a29b3a-64d3-7323-9468-b4898e0c0336','01a29b3a-64d3-7323-9468-b4863f4904d9','01a29b3a-64d3-7323-9468-b48786e963b9',580000,580000,580000,80000);
INSERT INTO "settlements" VALUES('01a29b3a-64e4-753f-b751-4580b801ad81','01a29b3a-64e3-73f2-9723-e652c4fabb40','01a29b3a-64db-70eb-87cb-841c35833ed8',580,580,580,80);
INSERT INTO "settlements" VALUES('01a29b3a-6505-7364-87a3-9541d6d3f254','01a29b3a-6504-708c-b145-9ec3201dceda','01a29b3a-64a1-75d8-bc87-2ff67ba8581d',1740000,1740000,1740000,240000);
INSERT INTO "settlements" VALUES('01a29b3a-650c-7076-8755-e9a633bb9156','01a29b3a-650b-77a1-9613-9958c7c1954c','01a29b3a-650b-77a1-9613-995943779071',11600,11600,11600,1600);
CREATE TABLE users (
    id TEXT PRIMARY KEY NOT NULL,
    username TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('owner', 'bookkeeper', 'viewer')),
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    created_at TEXT NOT NULL
);
INSERT INTO "users" VALUES('01a29b3a-6430-75dd-aa24-d17d241ef508','daniel','Daniel Suarez','$argon2id$v=19$m=19456,t=2,p=1$OA4o8pQ7tv+pKyd/uGYcDA$fMyoCaBVwFt7p25q23lMCUWfb/v1H+yLRU/dZFsyzJg','owner',1,'2026-12-22T00:50:24.944035Z');
CREATE INDEX journal_lines_account ON journal_lines (account_kind, account_key);
CREATE UNIQUE INDEX journal_entries_reverses ON journal_entries (reverses_id);
CREATE INDEX sessions_user ON sessions (user_id);
CREATE INDEX operations_kind_date ON operations (kind, op_date);
CREATE INDEX operations_related ON operations (related_id);
CREATE INDEX inventory_layers_fifo ON inventory_layers (product_id, layer_date, id);
CREATE INDEX open_items_kind ON open_items (kind, active, outstanding);
CREATE INDEX open_items_operation ON open_items (operation_id);
CREATE INDEX settlements_open_item ON settlements (open_item_id);
CREATE INDEX money_movements_account ON money_movements (account_id);
CREATE INDEX cost_adjustments_operation ON cost_adjustments (operation_id);
CREATE INDEX inventory_layers_operation ON inventory_layers (operation_id);
CREATE INDEX serial_movements_operation ON serial_movements (operation_id);
CREATE INDEX settlements_operation ON settlements (operation_id);
CREATE INDEX money_movements_operation ON money_movements (operation_id);
CREATE UNIQUE INDEX products_sku_ci_unique ON products (sku_key);
CREATE UNIQUE INDEX products_name_ci_unique ON products (name_key);
CREATE UNIQUE INDEX serial_items_live ON serial_items (product_id, serial)
    WHERE status IN ('in_stock', 'sold');
CREATE INDEX journal_entries_date ON journal_entries (entry_date);
CREATE INDEX operations_date ON operations (op_date, id);
CREATE INDEX inventory_consumptions_layer ON inventory_consumptions (layer_id);
CREATE INDEX cost_adjustments_layer ON cost_adjustments (layer_id);
CREATE INDEX cost_adjustments_serial ON cost_adjustments (serial_item_id);
CREATE VIEW operation_spans AS
    SELECT o.id, o.op_date AS effective_from, c.op_date AS effective_until
    FROM operations o LEFT JOIN operations c ON c.cancels_id = o.id;
COMMIT;
