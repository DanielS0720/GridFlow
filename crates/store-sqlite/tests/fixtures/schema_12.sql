BEGIN TRANSACTION;
CREATE TABLE _sqlx_migrations (
    version BIGINT PRIMARY KEY,
    description TEXT NOT NULL,
    installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    success BOOLEAN NOT NULL,
    checksum BLOB NOT NULL,
    execution_time BIGINT NOT NULL
);
INSERT INTO "_sqlx_migrations" VALUES(1,'init','2026-12-22 20:00:27',1,X'ED988659AC0D830DADDFB5A0CEC2D6CB439305AFDA4D01210A366AACD6626639AF0889DE946CA34E12FA6458F3988EC3',1764900);
INSERT INTO "_sqlx_migrations" VALUES(2,'buy sell','2026-12-22 20:00:27',1,X'7614AD6FFB60EFD0E375340254FB3A3B5C8CE647252D897E5F3C38C99CC52D7ACB47C697F9F8D15276182957730C594F',4078200);
INSERT INTO "_sqlx_migrations" VALUES(3,'cancellations','2026-12-22 20:00:27',1,X'27B7BBADE2CFB2CA87217BA09B7D05D2F420AFD241A5F7C8D339CCB7F3B283A038B829C0B53597B86C9EB7422F402228',1994400);
INSERT INTO "_sqlx_migrations" VALUES(4,'serial reuse','2026-12-22 20:00:27',1,X'D1D928233701AAD6E76F6C0E87E38437D5CA3D0CC8CA47AC2FA2969B986C8078212FA7DDC078B5A8421139D815BD40CD',2044600);
INSERT INTO "_sqlx_migrations" VALUES(5,'product keys','2026-12-22 20:00:27',1,X'7C88DAB9492BBA092AA8237872BAA5525D3723B74BE3920A79CE43BFCC9D8120DC63269A899958429B92D87851AD6E01',1975700);
INSERT INTO "_sqlx_migrations" VALUES(6,'serial reuse live','2026-12-22 20:00:27',1,X'21A7BFC9444C39101D81FBBAD057055A060DC0B62195B590DAE5DFD0BAA94F5A56A90516A8F22C60E714964ADA1661CC',1982800);
INSERT INTO "_sqlx_migrations" VALUES(7,'report settings','2026-12-22 20:00:27',1,X'8EED9B313409AA1B2E1A1FF630F764AC5F831F47C92C5449EDDAF52CC92116C0BEFF7CBE5D1D42289EFBF2FCC530B33B',3953600);
INSERT INTO "_sqlx_migrations" VALUES(8,'report reads','2026-12-22 20:00:27',1,X'8489E7F1295DE19DFE785EBB7919B43592F32E083D9BA8F3B55DA8329650E98309115209203DC4E045B1C1523B392E6F',1989300);
INSERT INTO "_sqlx_migrations" VALUES(9,'open item original base','2026-12-22 20:00:27',1,X'C387F55BA10644BC461730D1A096B870CC06FA60F98948C1A2DCB63EE552006712E3BFA90A90345FE4E47314537C0A5B',4061100);
INSERT INTO "_sqlx_migrations" VALUES(10,'report indexes','2026-12-22 20:00:27',1,X'6C3AAD572F33C473443E02F4270F6C8929DEA56A946E9C2BCE61672D40BC939B9F291E226AF8E4104D82DCBCD9DF17E9',2052100);
INSERT INTO "_sqlx_migrations" VALUES(11,'vat rates','2026-12-22 20:00:27',1,X'E325D203FFC2DB368AF50D6DA727B6107AD44202EF44AA92A0DBDA3EAF50525B393C1B88EE2A59C1019D1B8EA9803E60',2092300);
INSERT INTO "_sqlx_migrations" VALUES(12,'production','2026-12-22 20:00:27',1,X'E701A1BF0BEF69E8FCCFBF4D64A16755531B17D77E304DEFC96461FBB979029E512AA40876F29AC48A9C81CD6A045394',4063300);
CREATE TABLE business_logo (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    media_type TEXT NOT NULL CHECK (media_type IN ('image/png', 'image/jpeg', 'image/svg+xml')),
    bytes BLOB NOT NULL,
    sha256 BLOB NOT NULL,
    updated_at TEXT NOT NULL
);
INSERT INTO "business_logo" VALUES(1,'image/svg+xml',X'3C7376672077696474683D22313022206865696768743D2231302220786D6C6E733D22687474703A2F2F7777772E77332E6F72672F323030302F737667223E0A202020203C706174682066696C6C3D222331353635633022207374726F6B653D226E6F6E652220643D224D20302030204C2031302030204C203130203130204C2030203130205A222F3E0A3C2F7376673E0A',X'06F0DBAFFFE15E767B2FE77C16394C469FA78440C60A18CEAE857544C1F20978','2026-12-22T20:00:27.000000Z');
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
INSERT INTO "categories" VALUES('01a29f57-49e8-715a-9315-7090a3c0a0a5','Ventas','revenue',1,'2026-12-22T20:00:27.624278Z');
INSERT INTO "categories" VALUES('01a29f57-49e8-715a-9315-7091f40849b2','Servicios','revenue',1,'2026-12-22T20:00:27.624360Z');
INSERT INTO "categories" VALUES('01a29f57-49e8-715a-9315-7092739f17b7','Fletes de compra','cost_of_sales',1,'2026-12-22T20:00:27.624402Z');
INSERT INTO "categories" VALUES('01a29f57-49e8-715a-9315-70939599fa62','Renta','operating_expenses',1,'2026-12-22T20:00:27.624431Z');
INSERT INTO "categories" VALUES('01a29f57-49e8-715a-9315-70949f156fb1','Luz, agua e internet','operating_expenses',1,'2026-12-22T20:00:27.624456Z');
INSERT INTO "categories" VALUES('01a29f57-49e8-715a-9315-709565c1d328','Sueldos','operating_expenses',1,'2026-12-22T20:00:27.624481Z');
INSERT INTO "categories" VALUES('01a29f57-49e8-715a-9315-709624315738','Publicidad','operating_expenses',1,'2026-12-22T20:00:27.624507Z');
INSERT INTO "categories" VALUES('01a29f57-49e8-715a-9315-7097beaabf39','Papelería y oficina','operating_expenses',1,'2026-12-22T20:00:27.624532Z');
INSERT INTO "categories" VALUES('01a29f57-49e8-715a-9315-7098f4a3ef83','Comisiones bancarias','operating_expenses',1,'2026-12-22T20:00:27.624557Z');
INSERT INTO "categories" VALUES('01a29f57-49e8-715a-9315-7099a87ae137','Intereses ganados','other_income',1,'2026-12-22T20:00:27.624581Z');
INSERT INTO "categories" VALUES('01a29f57-49e8-715a-9315-709a5390c9da','Intereses pagados','other_expenses',1,'2026-12-22T20:00:27.624606Z');
INSERT INTO "categories" VALUES('01a29f57-49e8-715a-9315-709baffcb960','ISR','income_tax',1,'2026-12-22T20:00:27.624631Z');
CREATE TABLE contacts (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('customer', 'supplier', 'both')),
    tax_id TEXT,
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    created_at TEXT NOT NULL
);
INSERT INTO "contacts" VALUES('01a29f57-4a14-7397-ace8-6817c2379094','Constructora Norte','customer',NULL,1,'2026-12-22T20:00:27.668550Z');
INSERT INTO "contacts" VALUES('01a29f57-4a18-70e1-b496-c30417c3a54c','Cables USA','supplier',NULL,1,'2026-12-22T20:00:27.672464Z');
CREATE TABLE cost_adjustments (
    operation_id TEXT NOT NULL REFERENCES operations (id),
    layer_id TEXT REFERENCES inventory_layers (id),
    serial_item_id TEXT REFERENCES serial_items (id),
    amount INTEGER NOT NULL CHECK (amount > 0),
    CHECK ((layer_id IS NULL) <> (serial_item_id IS NULL))
);
INSERT INTO "cost_adjustments" VALUES('01a29f57-4a99-740e-985d-7862d972087f','01a29f57-4a91-74c7-b546-101aa433d849',NULL,500);
INSERT INTO "cost_adjustments" VALUES('01a29f57-4ac7-74e9-92f0-9d46d7837af8',NULL,'01a29f57-4abf-72c9-abcf-75ca2f2ce603',50000);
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
INSERT INTO "fixed_assets" VALUES('01a29f57-4a2d-720b-8d4e-6f46ae54767e','01a29f57-4a2d-720b-8d4e-6f454b992941','Office computer','computer',1200000,3000,'2027-01-08',NULL,0,'active',NULL);
CREATE TABLE inventory_consumptions (
    operation_id TEXT NOT NULL REFERENCES operations (id),
    line_no INTEGER NOT NULL,
    layer_id TEXT NOT NULL REFERENCES inventory_layers (id),
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    cost INTEGER NOT NULL CHECK (cost >= 0),
    PRIMARY KEY (operation_id, line_no, layer_id)
);
INSERT INTO "inventory_consumptions" VALUES('01a29f57-4a3d-70b7-9f48-0461e5088f09',0,'01a29f57-4a26-7768-a091-b98f0fd89d4d',50000,50000);
INSERT INTO "inventory_consumptions" VALUES('01a29f57-4a6b-73ce-bdb7-f66ada3b1042',0,'01a29f57-4a26-7768-a091-b98f0fd89d4d',50000,50000);
INSERT INTO "inventory_consumptions" VALUES('01a29f57-4a6b-73ce-bdb7-f66ada3b1042',0,'01a29f57-4a35-709e-b958-9044e2c27d4b',50000,87500);
INSERT INTO "inventory_consumptions" VALUES('01a29f57-4a81-7067-8b0e-18bfeb7ae3ae',0,'01a29f57-4a35-709e-b958-9044e2c27d4b',5000,8750);
INSERT INTO "inventory_consumptions" VALUES('01a29f57-4acf-7299-8b3e-c015fad92d53',0,'01a29f57-4a35-709e-b958-9044e2c27d4b',5000,8750);
INSERT INTO "inventory_consumptions" VALUES('01a29f57-4af1-7358-916f-4f5270cbdf68',1,'01a29f57-4ae9-73a6-aece-3c78706f7bea',500,900);
INSERT INTO "inventory_consumptions" VALUES('01a29f57-4af9-7544-8c01-b3370c00a15a',1,'01a29f57-4ae9-73a6-aece-3c78706f7bea',500,900);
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
INSERT INTO "inventory_layers" VALUES('01a29f57-4a26-7768-a091-b98f0fd89d4d','01a29f57-4a0c-77b5-a8dd-42cc91dc7daa','01a29f57-4a26-7768-a091-b98c7ba35ca1',1,'2026-12-31',100000,100000,0,0,1);
INSERT INTO "inventory_layers" VALUES('01a29f57-4a35-709e-b958-9044e2c27d4b','01a29f57-4a0c-77b5-a8dd-42cc91dc7daa','01a29f57-4a34-71ca-9855-57eea254c635',0,'2027-01-10',100000,175000,45000,78750,1);
INSERT INTO "inventory_layers" VALUES('01a29f57-4a7a-71ec-957b-0e863887b901','01a29f57-4a0c-77b5-a8dd-42cc91dc7daa','01a29f57-4a79-70aa-b2e9-7ed3fd2ef485',0,'2027-03-15',10000,13750,10000,13750,1);
INSERT INTO "inventory_layers" VALUES('01a29f57-4a91-74c7-b546-101aa433d849','01a29f57-4a0c-77b5-a8dd-42cc91dc7daa','01a29f57-4a90-71b6-a120-2e7216f377dd',0,'2027-03-26',10000,9500,10000,9500,1);
INSERT INTO "inventory_layers" VALUES('01a29f57-4ae9-73a6-aece-3c78706f7bea','01a29f57-4adc-75e3-8d69-a8a2530d9807','01a29f57-4ae8-7357-9333-fea0fb5db412',0,'2027-04-07',10000,18000,9500,17100,1);
INSERT INTO "inventory_layers" VALUES('01a29f57-4af1-7358-916f-4f54432497c4','01a29f57-4ae0-760c-b369-084fcb53a9a9','01a29f57-4af1-7358-916f-4f5270cbdf68',0,'2027-04-08',3000,900,3000,900,1);
INSERT INTO "inventory_layers" VALUES('01a29f57-4af9-7544-8c01-b3390b3c1279','01a29f57-4ae0-760c-b369-084fcb53a9a9','01a29f57-4af9-7544-8c01-b3370c00a15a',0,'2027-04-09',2000,900,2000,900,0);
CREATE TABLE journal_entries (
    id TEXT PRIMARY KEY NOT NULL,
    entry_date TEXT NOT NULL,
    memo TEXT NOT NULL,
    reverses_id TEXT REFERENCES journal_entries (id),
    created_at TEXT NOT NULL
);
INSERT INTO "journal_entries" VALUES('01a29f57-4a26-7768-a091-b98d837a78ef','2026-12-31','',NULL,'2026-12-22T20:00:27.686064Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a2d-720b-8d4e-6f48b054c4a4','2027-01-08','',NULL,'2026-12-22T20:00:27.693129Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a34-71ca-9855-57f073831b32','2027-01-10','',NULL,'2026-12-22T20:00:27.700944Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a3d-70b7-9f48-0463b3200849','2027-01-15','',NULL,'2026-12-22T20:00:27.709735Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a45-75a5-aabc-e2f716d10eb0','2027-01-20','',NULL,'2026-12-22T20:00:27.717008Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a51-7346-bd4f-3c80c741cc65','2027-02-05','',NULL,'2026-12-22T20:00:27.729324Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a59-7731-8724-4df5d60cfa05','2027-02-10','',NULL,'2026-12-22T20:00:27.737415Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a62-7353-a642-71e22e31f2ef','2027-02-20','',NULL,'2026-12-22T20:00:27.746990Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a6b-73ce-bdb7-f66cd764114d','2027-03-05','',NULL,'2026-12-22T20:00:27.755706Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a72-7130-a9d3-4f9a050c3274','2027-03-12','',NULL,'2026-12-22T20:00:27.762851Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a79-70aa-b2e9-7ed43116bdbc','2027-03-15','',NULL,'2026-12-22T20:00:27.769690Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a81-7067-8b0e-18c066e5ddde','2027-03-20','',NULL,'2026-12-22T20:00:27.777552Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a88-727d-8465-a75bbb7aa4f3','2027-03-25','',NULL,'2026-12-22T20:00:27.784909Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a90-71b6-a120-2e74547fb10c','2027-03-26','',NULL,'2026-12-22T20:00:27.792879Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4a99-740e-985d-7863388f9eb3','2027-03-28','',NULL,'2026-12-22T20:00:27.801583Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4aa6-7207-9b75-f21ce15e555e','2027-02-15','Reversal of 01a29f57-4a45-75a5-aabc-e2f716d10eb0','01a29f57-4a45-75a5-aabc-e2f716d10eb0','2026-12-22T20:00:27.814152Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4ab7-778f-a37c-41d919869804','2027-04-02','',NULL,'2026-12-22T20:00:27.831748Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4abe-70b4-90ad-9f4428a4394a','2027-04-03','',NULL,'2026-12-22T20:00:27.838991Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4ac7-74e9-92f0-9d478b58ef6e','2027-04-04','',NULL,'2026-12-22T20:00:27.847695Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4acf-7299-8b3e-c017c9156548','2027-04-05','',NULL,'2026-12-22T20:00:27.855319Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4ad8-778b-9d48-63396626c7b8','2027-04-05','Reversal of 01a29f57-4acf-7299-8b3e-c017c9156548','01a29f57-4acf-7299-8b3e-c017c9156548','2026-12-22T20:00:27.864398Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4ae8-7357-9333-fea2b9a65b95','2027-04-07','',NULL,'2026-12-22T20:00:27.880826Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4af1-7358-916f-4f5326ac2f29','2027-04-08','',NULL,'2026-12-22T20:00:27.889464Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4af9-7544-8c01-b3384979d79c','2027-04-09','',NULL,'2026-12-22T20:00:27.897240Z');
INSERT INTO "journal_entries" VALUES('01a29f57-4b02-7537-bf79-b53dbbc5f7a5','2027-04-09','Reversal of 01a29f57-4af9-7544-8c01-b3384979d79c','01a29f57-4af9-7544-8c01-b3384979d79c','2026-12-22T20:00:27.906645Z');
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
INSERT INTO "journal_lines" VALUES('01a29f57-4a26-7768-a091-b98d837a78ef',0,'money','01a29f57-4a1c-718e-8a4f-3401537f1fbb',100000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a26-7768-a091-b98d837a78ef',1,'money','01a29f57-4a20-7510-a412-4eb23a34805c',500000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a26-7768-a091-b98d837a78ef',2,'system','inventory',1600000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a26-7768-a091-b98d837a78ef',3,'system','accounts_receivable',116000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a26-7768-a091-b98d837a78ef',4,'system','vat_output_pending',0,16000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a26-7768-a091-b98d837a78ef',5,'system','opening_balance_equity',0,2300000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a2d-720b-8d4e-6f48b054c4a4',0,'system','fixed_assets',1200000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a2d-720b-8d4e-6f48b054c4a4',1,'system','vat_input_pending',192000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a2d-720b-8d4e-6f48b054c4a4',2,'system','accounts_payable',0,1392000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a34-71ca-9855-57f073831b32',0,'system','inventory',175000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a34-71ca-9855-57f073831b32',1,'system','vat_input_pending',28000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a34-71ca-9855-57f073831b32',2,'system','accounts_payable',0,203000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a3d-70b7-9f48-0463b3200849',0,'system','revenue',0,100000,'01a29f57-49e8-715a-9315-7090a3c0a0a5');
INSERT INTO "journal_lines" VALUES('01a29f57-4a3d-70b7-9f48-0463b3200849',1,'system','cost_of_sales',50000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a3d-70b7-9f48-0463b3200849',2,'system','inventory',0,50000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a3d-70b7-9f48-0463b3200849',3,'system','vat_output_pending',0,16000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a3d-70b7-9f48-0463b3200849',4,'system','accounts_receivable',116000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a3d-70b7-9f48-0463b3200849',5,'money','01a29f57-4a1c-718e-8a4f-3401537f1fbb',116000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a3d-70b7-9f48-0463b3200849',6,'system','accounts_receivable',0,116000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a3d-70b7-9f48-0463b3200849',7,'system','vat_output_pending',16000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a3d-70b7-9f48-0463b3200849',8,'system','vat_output_collected',0,16000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a45-75a5-aabc-e2f716d10eb0',0,'system','revenue',0,300000,'01a29f57-49e8-715a-9315-7091f40849b2');
INSERT INTO "journal_lines" VALUES('01a29f57-4a45-75a5-aabc-e2f716d10eb0',1,'system','vat_output_pending',0,48000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a45-75a5-aabc-e2f716d10eb0',2,'system','accounts_receivable',348000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a51-7346-bd4f-3c80c741cc65',0,'money','01a29f57-4a1c-718e-8a4f-3401537f1fbb',0,20300,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a51-7346-bd4f-3c80c741cc65',1,'system','accounts_payable',203000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a51-7346-bd4f-3c80c741cc65',2,'system','fx_gain',0,182700,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a51-7346-bd4f-3c80c741cc65',3,'system','vat_input_pending',0,28000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a51-7346-bd4f-3c80c741cc65',4,'system','vat_input_paid',28000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a59-7731-8724-4df5d60cfa05',0,'system','revenue',0,2500000,'01a29f57-49e8-715a-9315-7090a3c0a0a5');
INSERT INTO "journal_lines" VALUES('01a29f57-4a59-7731-8724-4df5d60cfa05',1,'system','cost_of_sales',1500000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a59-7731-8724-4df5d60cfa05',2,'system','inventory',0,1500000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a59-7731-8724-4df5d60cfa05',3,'system','vat_output_pending',0,400000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a59-7731-8724-4df5d60cfa05',4,'system','accounts_receivable',2900000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a62-7353-a642-71e22e31f2ef',0,'money','01a29f57-4a20-7510-a412-4eb23a34805c',1160000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a62-7353-a642-71e22e31f2ef',1,'system','accounts_receivable',0,1160000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a62-7353-a642-71e22e31f2ef',2,'system','vat_output_pending',160000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a62-7353-a642-71e22e31f2ef',3,'system','vat_output_collected',0,160000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a6b-73ce-bdb7-f66cd764114d',0,'system','revenue',0,200000,'01a29f57-49e8-715a-9315-7090a3c0a0a5');
INSERT INTO "journal_lines" VALUES('01a29f57-4a6b-73ce-bdb7-f66cd764114d',1,'system','cost_of_sales',137500,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a6b-73ce-bdb7-f66cd764114d',2,'system','inventory',0,137500,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a6b-73ce-bdb7-f66cd764114d',3,'system','vat_output_pending',0,32000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a6b-73ce-bdb7-f66cd764114d',4,'system','accounts_receivable',232000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a6b-73ce-bdb7-f66cd764114d',5,'money','01a29f57-4a1c-718e-8a4f-3401537f1fbb',232000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a6b-73ce-bdb7-f66cd764114d',6,'system','accounts_receivable',0,232000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a6b-73ce-bdb7-f66cd764114d',7,'system','vat_output_pending',32000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a6b-73ce-bdb7-f66cd764114d',8,'system','vat_output_collected',0,32000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a72-7130-a9d3-4f9a050c3274',0,'system','revenue',0,100000,'01a29f57-49e8-715a-9315-7091f40849b2');
INSERT INTO "journal_lines" VALUES('01a29f57-4a72-7130-a9d3-4f9a050c3274',1,'system','vat_output_pending',0,16000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a72-7130-a9d3-4f9a050c3274',2,'system','accounts_receivable',116000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a72-7130-a9d3-4f9a050c3274',3,'money','01a29f57-4a1c-718e-8a4f-3401537f1fbb',116000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a72-7130-a9d3-4f9a050c3274',4,'system','accounts_receivable',0,116000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a72-7130-a9d3-4f9a050c3274',5,'system','vat_output_pending',16000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a72-7130-a9d3-4f9a050c3274',6,'system','vat_output_collected',0,16000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a79-70aa-b2e9-7ed43116bdbc',0,'system','revenue',20000,0,'01a29f57-49e8-715a-9315-7090a3c0a0a5');
INSERT INTO "journal_lines" VALUES('01a29f57-4a79-70aa-b2e9-7ed43116bdbc',1,'system','inventory',13750,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a79-70aa-b2e9-7ed43116bdbc',2,'system','cost_of_sales',0,13750,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a79-70aa-b2e9-7ed43116bdbc',3,'system','vat_output_collected',3200,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a79-70aa-b2e9-7ed43116bdbc',4,'money','01a29f57-4a1c-718e-8a4f-3401537f1fbb',0,23200,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a81-7067-8b0e-18c066e5ddde',0,'system','shrinkage',8750,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a81-7067-8b0e-18c066e5ddde',1,'system','inventory',0,8750,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a88-727d-8465-a75bbb7aa4f3',0,'system','operating_expenses',500000,0,'01a29f57-49e8-715a-9315-70939599fa62');
INSERT INTO "journal_lines" VALUES('01a29f57-4a88-727d-8465-a75bbb7aa4f3',1,'system','vat_input_pending',80000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a88-727d-8465-a75bbb7aa4f3',2,'system','accounts_payable',0,580000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a88-727d-8465-a75bbb7aa4f3',3,'money','01a29f57-4a1c-718e-8a4f-3401537f1fbb',0,580000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a88-727d-8465-a75bbb7aa4f3',4,'system','accounts_payable',580000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a88-727d-8465-a75bbb7aa4f3',5,'system','vat_input_pending',0,80000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a88-727d-8465-a75bbb7aa4f3',6,'system','vat_input_paid',80000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a90-71b6-a120-2e74547fb10c',0,'system','inventory',10000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a90-71b6-a120-2e74547fb10c',1,'system','vat_input_pending',1600,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a90-71b6-a120-2e74547fb10c',2,'system','accounts_payable',0,11600,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a99-740e-985d-7863388f9eb3',0,'system','inventory',0,500,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a99-740e-985d-7863388f9eb3',1,'system','accounts_payable',580,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4a99-740e-985d-7863388f9eb3',2,'system','vat_input_pending',0,80,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4aa6-7207-9b75-f21ce15e555e',0,'system','revenue',300000,0,'01a29f57-49e8-715a-9315-7091f40849b2');
INSERT INTO "journal_lines" VALUES('01a29f57-4aa6-7207-9b75-f21ce15e555e',1,'system','vat_output_pending',48000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4aa6-7207-9b75-f21ce15e555e',2,'system','accounts_receivable',0,348000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ab7-778f-a37c-41d919869804',0,'system','revenue',2500000,0,'01a29f57-49e8-715a-9315-7090a3c0a0a5');
INSERT INTO "journal_lines" VALUES('01a29f57-4ab7-778f-a37c-41d919869804',1,'system','inventory',1500000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ab7-778f-a37c-41d919869804',2,'system','cost_of_sales',0,1500000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ab7-778f-a37c-41d919869804',3,'system','accounts_receivable',0,1740000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ab7-778f-a37c-41d919869804',4,'system','vat_output_pending',240000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ab7-778f-a37c-41d919869804',5,'system','vat_output_collected',160000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ab7-778f-a37c-41d919869804',6,'money','01a29f57-4a1c-718e-8a4f-3401537f1fbb',0,1160000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4abe-70b4-90ad-9f4428a4394a',0,'system','inventory',1000000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4abe-70b4-90ad-9f4428a4394a',1,'system','vat_input_pending',160000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4abe-70b4-90ad-9f4428a4394a',2,'system','accounts_payable',0,1160000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4abe-70b4-90ad-9f4428a4394a',3,'money','01a29f57-4a1c-718e-8a4f-3401537f1fbb',0,1160000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4abe-70b4-90ad-9f4428a4394a',4,'system','accounts_payable',1160000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4abe-70b4-90ad-9f4428a4394a',5,'system','vat_input_pending',0,160000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4abe-70b4-90ad-9f4428a4394a',6,'system','vat_input_paid',160000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ac7-74e9-92f0-9d478b58ef6e',0,'system','inventory',0,50000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ac7-74e9-92f0-9d478b58ef6e',1,'system','vat_input_paid',0,8000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ac7-74e9-92f0-9d478b58ef6e',2,'money','01a29f57-4a1c-718e-8a4f-3401537f1fbb',58000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4acf-7299-8b3e-c017c9156548',0,'system','revenue',0,10000,'01a29f57-49e8-715a-9315-7090a3c0a0a5');
INSERT INTO "journal_lines" VALUES('01a29f57-4acf-7299-8b3e-c017c9156548',1,'system','cost_of_sales',8750,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4acf-7299-8b3e-c017c9156548',2,'system','inventory',0,8750,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4acf-7299-8b3e-c017c9156548',3,'system','vat_output_pending',0,1600,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4acf-7299-8b3e-c017c9156548',4,'system','accounts_receivable',11600,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4acf-7299-8b3e-c017c9156548',5,'money','01a29f57-4a1c-718e-8a4f-3401537f1fbb',11600,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4acf-7299-8b3e-c017c9156548',6,'system','accounts_receivable',0,11600,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4acf-7299-8b3e-c017c9156548',7,'system','vat_output_pending',1600,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4acf-7299-8b3e-c017c9156548',8,'system','vat_output_collected',0,1600,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ad8-778b-9d48-63396626c7b8',0,'system','revenue',10000,0,'01a29f57-49e8-715a-9315-7090a3c0a0a5');
INSERT INTO "journal_lines" VALUES('01a29f57-4ad8-778b-9d48-63396626c7b8',1,'system','cost_of_sales',0,8750,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ad8-778b-9d48-63396626c7b8',2,'system','inventory',8750,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ad8-778b-9d48-63396626c7b8',3,'system','vat_output_pending',1600,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ad8-778b-9d48-63396626c7b8',4,'system','accounts_receivable',0,11600,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ad8-778b-9d48-63396626c7b8',5,'money','01a29f57-4a1c-718e-8a4f-3401537f1fbb',0,11600,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ad8-778b-9d48-63396626c7b8',6,'system','accounts_receivable',11600,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ad8-778b-9d48-63396626c7b8',7,'system','vat_output_pending',0,1600,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ad8-778b-9d48-63396626c7b8',8,'system','vat_output_collected',1600,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ae8-7357-9333-fea2b9a65b95',0,'system','inventory',18000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ae8-7357-9333-fea2b9a65b95',1,'system','accounts_payable',0,18000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ae8-7357-9333-fea2b9a65b95',2,'money','01a29f57-4a1c-718e-8a4f-3401537f1fbb',0,18000,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4ae8-7357-9333-fea2b9a65b95',3,'system','accounts_payable',18000,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4af1-7358-916f-4f5326ac2f29',0,'system','inventory',900,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4af1-7358-916f-4f5326ac2f29',1,'system','inventory',0,900,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4af9-7544-8c01-b3384979d79c',0,'system','inventory',900,0,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4af9-7544-8c01-b3384979d79c',1,'system','inventory',0,900,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4b02-7537-bf79-b53dbbc5f7a5',0,'system','inventory',0,900,NULL);
INSERT INTO "journal_lines" VALUES('01a29f57-4b02-7537-bf79-b53dbbc5f7a5',1,'system','inventory',900,0,NULL);
CREATE TABLE money_accounts (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN ('cash', 'bank', 'card', 'other')),
    currency TEXT NOT NULL,
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    created_at TEXT NOT NULL
);
INSERT INTO "money_accounts" VALUES('01a29f57-4a1c-718e-8a4f-3401537f1fbb','Banco','bank','MXN',1,'2026-12-22T20:00:27.676502Z');
INSERT INTO "money_accounts" VALUES('01a29f57-4a20-7510-a412-4eb23a34805c','Caja','cash','MXN',1,'2026-12-22T20:00:27.680451Z');
CREATE TABLE money_movements (
    id TEXT PRIMARY KEY NOT NULL,
    operation_id TEXT NOT NULL REFERENCES operations (id),
    account_id TEXT NOT NULL REFERENCES money_accounts (id),
    amount INTEGER NOT NULL,
    amount_base INTEGER NOT NULL
);
INSERT INTO "money_movements" VALUES('01a29f57-4a27-76df-89f6-e6bbf16649c4','01a29f57-4a26-7768-a091-b98c7ba35ca1','01a29f57-4a1c-718e-8a4f-3401537f1fbb',100000,100000);
INSERT INTO "money_movements" VALUES('01a29f57-4a27-76df-89f6-e6bc70048588','01a29f57-4a26-7768-a091-b98c7ba35ca1','01a29f57-4a20-7510-a412-4eb23a34805c',500000,500000);
INSERT INTO "money_movements" VALUES('01a29f57-4a3e-77c5-988f-1ee226364ccb','01a29f57-4a3d-70b7-9f48-0461e5088f09','01a29f57-4a1c-718e-8a4f-3401537f1fbb',116000,116000);
INSERT INTO "money_movements" VALUES('01a29f57-4a51-7346-bd4f-3c829034a2d9','01a29f57-4a51-7346-bd4f-3c7f6ab41719','01a29f57-4a1c-718e-8a4f-3401537f1fbb',-20300,-20300);
INSERT INTO "money_movements" VALUES('01a29f57-4a63-73db-93f4-e1d9ce0e5cab','01a29f57-4a62-7353-a642-71e12a0784cc','01a29f57-4a20-7510-a412-4eb23a34805c',1160000,1160000);
INSERT INTO "money_movements" VALUES('01a29f57-4a6c-75dd-99cc-8444dada39b4','01a29f57-4a6b-73ce-bdb7-f66ada3b1042','01a29f57-4a1c-718e-8a4f-3401537f1fbb',232000,232000);
INSERT INTO "money_movements" VALUES('01a29f57-4a73-72ed-b1b8-6d6123aa627d','01a29f57-4a72-7130-a9d3-4f98ed9a852d','01a29f57-4a1c-718e-8a4f-3401537f1fbb',116000,116000);
INSERT INTO "money_movements" VALUES('01a29f57-4a7a-71ec-957b-0e8791f4d7db','01a29f57-4a79-70aa-b2e9-7ed3fd2ef485','01a29f57-4a1c-718e-8a4f-3401537f1fbb',-23200,-23200);
INSERT INTO "money_movements" VALUES('01a29f57-4a89-75d8-96e6-9ae5e9b07ddd','01a29f57-4a88-727d-8465-a7591200cafb','01a29f57-4a1c-718e-8a4f-3401537f1fbb',-580000,-580000);
INSERT INTO "money_movements" VALUES('01a29f57-4ab8-77ef-a5be-ba30346da66c','01a29f57-4ab7-778f-a37c-41d808d06802','01a29f57-4a1c-718e-8a4f-3401537f1fbb',-1160000,-1160000);
INSERT INTO "money_movements" VALUES('01a29f57-4abf-72c9-abcf-75cca58d4352','01a29f57-4abe-70b4-90ad-9f428276b155','01a29f57-4a1c-718e-8a4f-3401537f1fbb',-1160000,-1160000);
INSERT INTO "money_movements" VALUES('01a29f57-4ac8-72bb-8433-ac1fa7a576ef','01a29f57-4ac7-74e9-92f0-9d46d7837af8','01a29f57-4a1c-718e-8a4f-3401537f1fbb',58000,58000);
INSERT INTO "money_movements" VALUES('01a29f57-4ad0-779c-ba15-713f18699f49','01a29f57-4acf-7299-8b3e-c015fad92d53','01a29f57-4a1c-718e-8a4f-3401537f1fbb',11600,11600);
INSERT INTO "money_movements" VALUES('01a29f57-4ad8-778b-9d48-633bc63293bb','01a29f57-4ad8-778b-9d48-633ad224663f','01a29f57-4a1c-718e-8a4f-3401537f1fbb',-11600,-11600);
INSERT INTO "money_movements" VALUES('01a29f57-4ae9-73a6-aece-3c7af9d2f8ba','01a29f57-4ae8-7357-9333-fea0fb5db412','01a29f57-4a1c-718e-8a4f-3401537f1fbb',-18000,-18000);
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
INSERT INTO "open_items" VALUES('01a29f57-4a26-7768-a091-b9908baf5bde','01a29f57-4a26-7768-a091-b98c7ba35ca1','receivable','01a29f57-4a14-7397-ace8-6817c2379094','MXN','2027-01-31',116000,116000,116000,16000,1,116000,16000);
INSERT INTO "open_items" VALUES('01a29f57-4a2d-720b-8d4e-6f47428affc9','01a29f57-4a2d-720b-8d4e-6f454b992941','payable','01a29f57-4a18-70e1-b496-c30417c3a54c','MXN',NULL,1392000,1392000,1392000,192000,1,1392000,192000);
INSERT INTO "open_items" VALUES('01a29f57-4a34-71ca-9855-57ef1bd7c2c3','01a29f57-4a34-71ca-9855-57eea254c635','payable','01a29f57-4a18-70e1-b496-c30417c3a54c','USD',NULL,11600,0,0,0,1,203000,28000);
INSERT INTO "open_items" VALUES('01a29f57-4a3d-70b7-9f48-0462513413b2','01a29f57-4a3d-70b7-9f48-0461e5088f09','receivable','01a29f57-4a14-7397-ace8-6817c2379094','MXN',NULL,116000,0,0,0,1,116000,16000);
INSERT INTO "open_items" VALUES('01a29f57-4a44-736a-81fe-06b58a840d35','01a29f57-4a44-736a-81fe-06b4003f587a','receivable','01a29f57-4a14-7397-ace8-6817c2379094','MXN',NULL,348000,0,0,0,0,348000,48000);
INSERT INTO "open_items" VALUES('01a29f57-4a59-7731-8724-4df4f7dd5e4d','01a29f57-4a59-7731-8724-4df33ec925e6','receivable','01a29f57-4a14-7397-ace8-6817c2379094','MXN',NULL,2900000,0,0,0,1,2900000,400000);
INSERT INTO "open_items" VALUES('01a29f57-4a6b-73ce-bdb7-f66b9223248c','01a29f57-4a6b-73ce-bdb7-f66ada3b1042','receivable','01a29f57-4a14-7397-ace8-6817c2379094','MXN',NULL,232000,0,0,0,1,232000,32000);
INSERT INTO "open_items" VALUES('01a29f57-4a72-7130-a9d3-4f991515542b','01a29f57-4a72-7130-a9d3-4f98ed9a852d','receivable',NULL,'MXN',NULL,116000,0,0,0,1,116000,16000);
INSERT INTO "open_items" VALUES('01a29f57-4a88-727d-8465-a75ac46cc89a','01a29f57-4a88-727d-8465-a7591200cafb','payable',NULL,'MXN',NULL,580000,0,0,0,1,580000,80000);
INSERT INTO "open_items" VALUES('01a29f57-4a90-71b6-a120-2e7319ceb9a1','01a29f57-4a90-71b6-a120-2e7216f377dd','payable','01a29f57-4a18-70e1-b496-c30417c3a54c','MXN',NULL,11600,11020,11020,1520,1,11600,1600);
INSERT INTO "open_items" VALUES('01a29f57-4abe-70b4-90ad-9f43cd44146f','01a29f57-4abe-70b4-90ad-9f428276b155','payable',NULL,'MXN',NULL,1160000,0,0,0,1,1160000,160000);
INSERT INTO "open_items" VALUES('01a29f57-4acf-7299-8b3e-c016d3657642','01a29f57-4acf-7299-8b3e-c015fad92d53','receivable',NULL,'MXN',NULL,11600,0,0,0,0,11600,1600);
INSERT INTO "open_items" VALUES('01a29f57-4ae8-7357-9333-fea1477962d6','01a29f57-4ae8-7357-9333-fea0fb5db412','payable',NULL,'MXN',NULL,18000,0,0,0,1,18000,0);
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
    CHECK (adjustment_kind IN ('shrinkage', 'count')), production_role TEXT
    CHECK (production_role IN ('input', 'output')),
    PRIMARY KEY (operation_id, line_no),
    CHECK ((source_operation_id IS NULL) = (source_line_no IS NULL)),
    FOREIGN KEY (source_operation_id, source_line_no) REFERENCES operation_lines (operation_id, line_no)
);
INSERT INTO "operation_lines" VALUES('01a29f57-4a26-7768-a091-b98c7ba35ca1',0,'01a29f57-4a08-7299-a56f-f3eb7f3ea41c',NULL,NULL,'Laptop',1000,NULL,1500000,'exempt',NULL,0,1500000,1500000,0,0,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4a26-7768-a091-b98c7ba35ca1',1,'01a29f57-4a0c-77b5-a8dd-42cc91dc7daa',NULL,NULL,'Cable',100000,NULL,100000,'exempt',NULL,0,100000,100000,0,0,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4a2d-720b-8d4e-6f454b992941',0,NULL,NULL,'01a29f57-4a2d-720b-8d4e-6f46ae54767e','Office computer',NULL,NULL,1200000,'rate',1600,192000,1392000,1200000,192000,0,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4a34-71ca-9855-57eea254c635',0,'01a29f57-4a0c-77b5-a8dd-42cc91dc7daa',NULL,NULL,'Cable',100000,100,10000,'rate',1600,1600,11600,175000,28000,0,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4a3d-70b7-9f48-0461e5088f09',0,'01a29f57-4a0c-77b5-a8dd-42cc91dc7daa','01a29f57-49e8-715a-9315-7090a3c0a0a5',NULL,'Cable',50000,2000,100000,'rate',1600,16000,116000,100000,16000,50000,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4a44-736a-81fe-06b4003f587a',0,'01a29f57-4a10-7122-bec3-89ebbea232ac','01a29f57-49e8-715a-9315-7091f40849b2',NULL,'Repair',1000,300000,300000,'rate',1600,48000,348000,300000,48000,0,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4a59-7731-8724-4df33ec925e6',0,'01a29f57-4a08-7299-a56f-f3eb7f3ea41c','01a29f57-49e8-715a-9315-7090a3c0a0a5',NULL,'Laptop',1000,2500000,2500000,'rate',1600,400000,2900000,2500000,400000,1500000,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4a6b-73ce-bdb7-f66ada3b1042',0,'01a29f57-4a0c-77b5-a8dd-42cc91dc7daa','01a29f57-49e8-715a-9315-7090a3c0a0a5',NULL,'Cable',100000,2000,200000,'rate',1600,32000,232000,200000,32000,137500,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4a72-7130-a9d3-4f98ed9a852d',0,'01a29f57-4a10-7122-bec3-89ebbea232ac','01a29f57-49e8-715a-9315-7091f40849b2',NULL,'Repair',1000,100000,100000,'rate',1600,16000,116000,100000,16000,0,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4a79-70aa-b2e9-7ed3fd2ef485',0,'01a29f57-4a0c-77b5-a8dd-42cc91dc7daa','01a29f57-49e8-715a-9315-7090a3c0a0a5',NULL,'Cable',10000,2000,20000,'rate',1600,3200,23200,20000,3200,13750,'01a29f57-4a6b-73ce-bdb7-f66ada3b1042',0,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4a81-7067-8b0e-18bfeb7ae3ae',0,'01a29f57-4a0c-77b5-a8dd-42cc91dc7daa',NULL,NULL,'Cable',5000,NULL,0,'exempt',NULL,0,0,0,0,8750,NULL,NULL,'shrinkage',NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4a88-727d-8465-a7591200cafb',0,NULL,'01a29f57-49e8-715a-9315-70939599fa62',NULL,'March rent',NULL,NULL,500000,'rate',1600,80000,580000,500000,80000,0,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4a90-71b6-a120-2e7216f377dd',0,'01a29f57-4a0c-77b5-a8dd-42cc91dc7daa',NULL,NULL,'Cable',10000,1000,10000,'rate',1600,1600,11600,10000,1600,0,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4a99-740e-985d-7862d972087f',0,'01a29f57-4a0c-77b5-a8dd-42cc91dc7daa',NULL,NULL,'Cable',NULL,NULL,500,'rate',1600,80,580,500,80,0,'01a29f57-4a90-71b6-a120-2e7216f377dd',0,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4ab7-778f-a37c-41d808d06802',0,'01a29f57-4a08-7299-a56f-f3eb7f3ea41c','01a29f57-49e8-715a-9315-7090a3c0a0a5',NULL,'Laptop',1000,2500000,2500000,'rate',1600,400000,2900000,2500000,400000,1500000,'01a29f57-4a59-7731-8724-4df33ec925e6',0,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4abe-70b4-90ad-9f428276b155',0,'01a29f57-4a08-7299-a56f-f3eb7f3ea41c',NULL,NULL,'Laptop',1000,1000000,1000000,'rate',1600,160000,1160000,1000000,160000,0,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4ac7-74e9-92f0-9d46d7837af8',0,'01a29f57-4a08-7299-a56f-f3eb7f3ea41c',NULL,NULL,'Laptop',NULL,NULL,50000,'rate',1600,8000,58000,50000,8000,0,'01a29f57-4abe-70b4-90ad-9f428276b155',0,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4acf-7299-8b3e-c015fad92d53',0,'01a29f57-4a0c-77b5-a8dd-42cc91dc7daa','01a29f57-49e8-715a-9315-7090a3c0a0a5',NULL,'Cable',5000,2000,10000,'rate',1600,1600,11600,10000,1600,8750,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4ae8-7357-9333-fea0fb5db412',0,'01a29f57-4adc-75e3-8d69-a8a2530d9807',NULL,NULL,'Harina',10000,1800,18000,'exempt',NULL,0,18000,18000,0,0,NULL,NULL,NULL,NULL);
INSERT INTO "operation_lines" VALUES('01a29f57-4af1-7358-916f-4f5270cbdf68',0,'01a29f57-4ae0-760c-b369-084fcb53a9a9',NULL,NULL,'Pastel',3000,NULL,0,'exempt',NULL,0,0,0,0,900,NULL,NULL,NULL,'output');
INSERT INTO "operation_lines" VALUES('01a29f57-4af1-7358-916f-4f5270cbdf68',1,'01a29f57-4adc-75e3-8d69-a8a2530d9807',NULL,NULL,'Harina',500,NULL,0,'exempt',NULL,0,0,0,0,900,NULL,NULL,NULL,'input');
INSERT INTO "operation_lines" VALUES('01a29f57-4af9-7544-8c01-b3370c00a15a',0,'01a29f57-4ae0-760c-b369-084fcb53a9a9',NULL,NULL,'Pastel',2000,NULL,0,'exempt',NULL,0,0,0,0,900,NULL,NULL,NULL,'output');
INSERT INTO "operation_lines" VALUES('01a29f57-4af9-7544-8c01-b3370c00a15a',1,'01a29f57-4adc-75e3-8d69-a8a2530d9807',NULL,NULL,'Harina',500,NULL,0,'exempt',NULL,0,0,0,0,900,NULL,NULL,NULL,'input');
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
INSERT INTO "operations" VALUES('01a29f57-4a26-7768-a091-b98c7ba35ca1','opening','2026-12-31',NULL,'MXN',NULL,'','active',NULL,NULL,'01a29f57-4a26-7768-a091-b98d837a78ef','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.686019Z');
INSERT INTO "operations" VALUES('01a29f57-4a2d-720b-8d4e-6f454b992941','asset_purchase','2027-01-08','01a29f57-4a18-70e1-b496-c30417c3a54c','MXN',NULL,'','active',NULL,NULL,'01a29f57-4a2d-720b-8d4e-6f48b054c4a4','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.693117Z');
INSERT INTO "operations" VALUES('01a29f57-4a34-71ca-9855-57eea254c635','purchase','2027-01-10','01a29f57-4a18-70e1-b496-c30417c3a54c','USD',17500000,'','active',NULL,NULL,'01a29f57-4a34-71ca-9855-57f073831b32','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.700906Z');
INSERT INTO "operations" VALUES('01a29f57-4a3d-70b7-9f48-0461e5088f09','sale','2027-01-15','01a29f57-4a14-7397-ace8-6817c2379094','MXN',NULL,'','active',NULL,NULL,'01a29f57-4a3d-70b7-9f48-0463b3200849','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.709684Z');
INSERT INTO "operations" VALUES('01a29f57-4a44-736a-81fe-06b4003f587a','sale','2027-01-20','01a29f57-4a14-7397-ace8-6817c2379094','MXN',NULL,'','cancelled',NULL,NULL,'01a29f57-4a45-75a5-aabc-e2f716d10eb0','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.716988Z');
INSERT INTO "operations" VALUES('01a29f57-4a51-7346-bd4f-3c7f6ab41719','payment','2027-02-05','01a29f57-4a18-70e1-b496-c30417c3a54c','MXN',NULL,'','active',NULL,NULL,'01a29f57-4a51-7346-bd4f-3c80c741cc65','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.729316Z');
INSERT INTO "operations" VALUES('01a29f57-4a59-7731-8724-4df33ec925e6','sale','2027-02-10','01a29f57-4a14-7397-ace8-6817c2379094','MXN',NULL,'','active',NULL,NULL,'01a29f57-4a59-7731-8724-4df5d60cfa05','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.737386Z');
INSERT INTO "operations" VALUES('01a29f57-4a62-7353-a642-71e12a0784cc','collection','2027-02-20','01a29f57-4a14-7397-ace8-6817c2379094','MXN',NULL,'','active',NULL,NULL,'01a29f57-4a62-7353-a642-71e22e31f2ef','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.746984Z');
INSERT INTO "operations" VALUES('01a29f57-4a6b-73ce-bdb7-f66ada3b1042','sale','2027-03-05','01a29f57-4a14-7397-ace8-6817c2379094','MXN',NULL,'','active',NULL,NULL,'01a29f57-4a6b-73ce-bdb7-f66cd764114d','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.755672Z');
INSERT INTO "operations" VALUES('01a29f57-4a72-7130-a9d3-4f98ed9a852d','sale','2027-03-12',NULL,'MXN',NULL,'','active',NULL,NULL,'01a29f57-4a72-7130-a9d3-4f9a050c3274','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.762833Z');
INSERT INTO "operations" VALUES('01a29f57-4a79-70aa-b2e9-7ed3fd2ef485','customer_return','2027-03-15','01a29f57-4a14-7397-ace8-6817c2379094','MXN',NULL,'','active','01a29f57-4a6b-73ce-bdb7-f66ada3b1042',NULL,'01a29f57-4a79-70aa-b2e9-7ed43116bdbc','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.769671Z');
INSERT INTO "operations" VALUES('01a29f57-4a81-7067-8b0e-18bfeb7ae3ae','inventory_adjustment','2027-03-20',NULL,'MXN',NULL,'','active',NULL,NULL,'01a29f57-4a81-7067-8b0e-18c066e5ddde','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.777518Z');
INSERT INTO "operations" VALUES('01a29f57-4a88-727d-8465-a7591200cafb','expense','2027-03-25',NULL,'MXN',NULL,'','active',NULL,NULL,'01a29f57-4a88-727d-8465-a75bbb7aa4f3','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.784886Z');
INSERT INTO "operations" VALUES('01a29f57-4a90-71b6-a120-2e7216f377dd','purchase','2027-03-26','01a29f57-4a18-70e1-b496-c30417c3a54c','MXN',NULL,'','active',NULL,NULL,'01a29f57-4a90-71b6-a120-2e74547fb10c','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.792866Z');
INSERT INTO "operations" VALUES('01a29f57-4a99-740e-985d-7862d972087f','purchase_discount','2027-03-28','01a29f57-4a18-70e1-b496-c30417c3a54c','MXN',NULL,'','active','01a29f57-4a90-71b6-a120-2e7216f377dd',NULL,'01a29f57-4a99-740e-985d-7863388f9eb3','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.801555Z');
INSERT INTO "operations" VALUES('01a29f57-4aa6-7207-9b75-f21da88746b8','cancellation','2027-02-15','01a29f57-4a14-7397-ace8-6817c2379094','MXN',NULL,'','active',NULL,'01a29f57-4a44-736a-81fe-06b4003f587a','01a29f57-4aa6-7207-9b75-f21ce15e555e','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.814147Z');
INSERT INTO "operations" VALUES('01a29f57-4ab7-778f-a37c-41d808d06802','customer_return','2027-04-02','01a29f57-4a14-7397-ace8-6817c2379094','MXN',NULL,'','active','01a29f57-4a59-7731-8724-4df33ec925e6',NULL,'01a29f57-4ab7-778f-a37c-41d919869804','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.831717Z');
INSERT INTO "operations" VALUES('01a29f57-4abe-70b4-90ad-9f428276b155','purchase','2027-04-03',NULL,'MXN',NULL,'','active',NULL,NULL,'01a29f57-4abe-70b4-90ad-9f4428a4394a','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.838967Z');
INSERT INTO "operations" VALUES('01a29f57-4ac7-74e9-92f0-9d46d7837af8','purchase_discount','2027-04-04',NULL,'MXN',NULL,'','active','01a29f57-4abe-70b4-90ad-9f428276b155',NULL,'01a29f57-4ac7-74e9-92f0-9d478b58ef6e','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.847673Z');
INSERT INTO "operations" VALUES('01a29f57-4acf-7299-8b3e-c015fad92d53','sale','2027-04-05',NULL,'MXN',NULL,'','cancelled',NULL,NULL,'01a29f57-4acf-7299-8b3e-c017c9156548','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.855292Z');
INSERT INTO "operations" VALUES('01a29f57-4ad8-778b-9d48-633ad224663f','cancellation','2027-04-05',NULL,'MXN',NULL,'','active',NULL,'01a29f57-4acf-7299-8b3e-c015fad92d53','01a29f57-4ad8-778b-9d48-63396626c7b8','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.864393Z');
INSERT INTO "operations" VALUES('01a29f57-4ae8-7357-9333-fea0fb5db412','purchase','2027-04-07',NULL,'MXN',NULL,'','active',NULL,NULL,'01a29f57-4ae8-7357-9333-fea2b9a65b95','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.880806Z');
INSERT INTO "operations" VALUES('01a29f57-4af1-7358-916f-4f5270cbdf68','production','2027-04-08',NULL,'MXN',NULL,'','active',NULL,NULL,'01a29f57-4af1-7358-916f-4f5326ac2f29','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.889437Z');
INSERT INTO "operations" VALUES('01a29f57-4af9-7544-8c01-b3370c00a15a','production','2027-04-09',NULL,'MXN',NULL,'','cancelled',NULL,NULL,'01a29f57-4af9-7544-8c01-b3384979d79c','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.897216Z');
INSERT INTO "operations" VALUES('01a29f57-4b02-7537-bf79-b53ec165c0b5','cancellation','2027-04-09',NULL,'MXN',NULL,'','active',NULL,'01a29f57-4af9-7544-8c01-b3370c00a15a','01a29f57-4b02-7537-bf79-b53dbbc5f7a5','01a29f57-49e8-715a-9315-708fac1bca83','2026-12-22T20:00:27.906640Z');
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
INSERT INTO "products" VALUES('01a29f57-4a08-7299-a56f-f3eb7f3ea41c',NULL,'Laptop','resale',1,'pza','01a29f57-49e8-715a-9315-7090a3c0a0a5',1,'2026-12-22T20:00:27.656739Z',NULL,'laptop');
INSERT INTO "products" VALUES('01a29f57-4a0c-77b5-a8dd-42cc91dc7daa',NULL,'Cable','resale',0,'m','01a29f57-49e8-715a-9315-7090a3c0a0a5',1,'2026-12-22T20:00:27.660635Z',NULL,'cable');
INSERT INTO "products" VALUES('01a29f57-4a10-7122-bec3-89ebbea232ac',NULL,'Repair','service',0,'hr','01a29f57-49e8-715a-9315-7091f40849b2',1,'2026-12-22T20:00:27.664602Z',NULL,'repair');
INSERT INTO "products" VALUES('01a29f57-4adc-75e3-8d69-a8a2530d9807',NULL,'Harina','raw_material',0,'kg',NULL,1,'2026-12-22T20:00:27.868619Z',NULL,'harina');
INSERT INTO "products" VALUES('01a29f57-4ae0-760c-b369-084fcb53a9a9',NULL,'Pastel','finished_good',0,'pza',NULL,1,'2026-12-22T20:00:27.872533Z',NULL,'pastel');
CREATE TABLE recipe_lines (
    product_id TEXT NOT NULL REFERENCES recipes (product_id),
    line_no INTEGER NOT NULL,
    input_product_id TEXT NOT NULL REFERENCES products (id),
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    unit TEXT NOT NULL,
    PRIMARY KEY (product_id, line_no)
);
INSERT INTO "recipe_lines" VALUES('01a29f57-4ae0-760c-b369-084fcb53a9a9',0,'01a29f57-4adc-75e3-8d69-a8a2530d9807',500000,'g');
CREATE TABLE recipes (
    product_id TEXT PRIMARY KEY NOT NULL REFERENCES products (id),
    yield_qty INTEGER NOT NULL CHECK (yield_qty > 0),
    notes TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    updated_by TEXT NOT NULL REFERENCES users (id)
);
INSERT INTO "recipes" VALUES('01a29f57-4ae0-760c-b369-084fcb53a9a9',2000,'Two at a time','2026-12-22T20:00:27.876817Z','01a29f57-49e8-715a-9315-708fac1bca83');
CREATE TABLE serial_items (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products (id),
    serial TEXT NOT NULL,
    cost INTEGER NOT NULL CHECK (cost >= 0),
    status TEXT NOT NULL CHECK (status IN ('in_stock', 'sold', 'returned', 'written_off', 'cancelled'))
);
INSERT INTO "serial_items" VALUES('01a29f57-4a26-7768-a091-b98eb8c3281a','01a29f57-4a08-7299-a56f-f3eb7f3ea41c','LT-1',1500000,'in_stock');
INSERT INTO "serial_items" VALUES('01a29f57-4abf-72c9-abcf-75ca2f2ce603','01a29f57-4a08-7299-a56f-f3eb7f3ea41c','LT-2',950000,'in_stock');
CREATE TABLE serial_movements (
    serial_item_id TEXT NOT NULL REFERENCES serial_items (id),
    operation_id TEXT NOT NULL REFERENCES operations (id),
    line_no INTEGER NOT NULL,
    direction TEXT NOT NULL CHECK (direction IN ('in', 'out')),
    cost INTEGER NOT NULL,
    PRIMARY KEY (serial_item_id, operation_id)
);
INSERT INTO "serial_movements" VALUES('01a29f57-4a26-7768-a091-b98eb8c3281a','01a29f57-4a26-7768-a091-b98c7ba35ca1',0,'in',1500000);
INSERT INTO "serial_movements" VALUES('01a29f57-4a26-7768-a091-b98eb8c3281a','01a29f57-4a59-7731-8724-4df33ec925e6',0,'out',1500000);
INSERT INTO "serial_movements" VALUES('01a29f57-4a26-7768-a091-b98eb8c3281a','01a29f57-4ab7-778f-a37c-41d808d06802',0,'in',1500000);
INSERT INTO "serial_movements" VALUES('01a29f57-4abf-72c9-abcf-75ca2f2ce603','01a29f57-4abe-70b4-90ad-9f428276b155',0,'in',1000000);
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
INSERT INTO "settlements" VALUES('01a29f57-4a3e-77c5-988f-1ee13aabbacd','01a29f57-4a3d-70b7-9f48-0461e5088f09','01a29f57-4a3d-70b7-9f48-0462513413b2',116000,116000,116000,16000);
INSERT INTO "settlements" VALUES('01a29f57-4a51-7346-bd4f-3c81f6d5a35a','01a29f57-4a51-7346-bd4f-3c7f6ab41719','01a29f57-4a34-71ca-9855-57ef1bd7c2c3',11600,203000,20300,28000);
INSERT INTO "settlements" VALUES('01a29f57-4a63-73db-93f4-e1d8ed1f2a33','01a29f57-4a62-7353-a642-71e12a0784cc','01a29f57-4a59-7731-8724-4df4f7dd5e4d',1160000,1160000,1160000,160000);
INSERT INTO "settlements" VALUES('01a29f57-4a6c-75dd-99cc-84439b2e458c','01a29f57-4a6b-73ce-bdb7-f66ada3b1042','01a29f57-4a6b-73ce-bdb7-f66b9223248c',232000,232000,232000,32000);
INSERT INTO "settlements" VALUES('01a29f57-4a73-72ed-b1b8-6d60162a39ef','01a29f57-4a72-7130-a9d3-4f98ed9a852d','01a29f57-4a72-7130-a9d3-4f991515542b',116000,116000,116000,16000);
INSERT INTO "settlements" VALUES('01a29f57-4a89-75d8-96e6-9ae4b0b394ba','01a29f57-4a88-727d-8465-a7591200cafb','01a29f57-4a88-727d-8465-a75ac46cc89a',580000,580000,580000,80000);
INSERT INTO "settlements" VALUES('01a29f57-4a9a-7546-8cd4-9ebc18ef70a3','01a29f57-4a99-740e-985d-7862d972087f','01a29f57-4a90-71b6-a120-2e7319ceb9a1',580,580,580,80);
INSERT INTO "settlements" VALUES('01a29f57-4ab8-77ef-a5be-ba2f59729ce7','01a29f57-4ab7-778f-a37c-41d808d06802','01a29f57-4a59-7731-8724-4df4f7dd5e4d',1740000,1740000,1740000,240000);
INSERT INTO "settlements" VALUES('01a29f57-4abf-72c9-abcf-75cb1a77f7c4','01a29f57-4abe-70b4-90ad-9f428276b155','01a29f57-4abe-70b4-90ad-9f43cd44146f',1160000,1160000,1160000,160000);
INSERT INTO "settlements" VALUES('01a29f57-4acf-7299-8b3e-c0182c66130d','01a29f57-4acf-7299-8b3e-c015fad92d53','01a29f57-4acf-7299-8b3e-c016d3657642',11600,11600,11600,1600);
INSERT INTO "settlements" VALUES('01a29f57-4ae9-73a6-aece-3c798f182820','01a29f57-4ae8-7357-9333-fea0fb5db412','01a29f57-4ae8-7357-9333-fea1477962d6',18000,18000,18000,0);
CREATE TABLE users (
    id TEXT PRIMARY KEY NOT NULL,
    username TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('owner', 'bookkeeper', 'viewer')),
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    created_at TEXT NOT NULL
);
INSERT INTO "users" VALUES('01a29f57-49e8-715a-9315-708fac1bca83','daniel','Daniel Suarez','$argon2id$v=19$m=19456,t=2,p=1$kKPyGCX1gDXqXni1fEPepQ$Hp8zQhvQJMZDJI29C5M3/rfezKZmX/4TuDZ9siw8UcQ','owner',1,'2026-12-22T20:00:27.624141Z');
CREATE INDEX journal_lines_account ON journal_lines (account_kind, account_key);
CREATE UNIQUE INDEX journal_entries_reverses ON journal_entries (reverses_id);
CREATE INDEX sessions_user ON sessions (user_id);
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
CREATE INDEX inventory_consumptions_layer ON inventory_consumptions (layer_id);
CREATE INDEX cost_adjustments_layer ON cost_adjustments (layer_id);
CREATE INDEX cost_adjustments_serial ON cost_adjustments (serial_item_id);
CREATE INDEX operations_related ON operations (related_id);
CREATE INDEX operations_kind_date ON operations (kind, op_date);
CREATE INDEX operations_date ON operations (op_date, id);
CREATE VIEW operation_spans AS
    SELECT o.id, o.op_date AS effective_from, c.op_date AS effective_until
    FROM operations o LEFT JOIN operations c ON c.cancels_id = o.id;
COMMIT;
