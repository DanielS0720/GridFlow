-- Report reads (spec §7.7, D4-A).
--
-- When an operation's effect is in force: from its own date until the date of its cancellation,
-- if it has one. Flow reports count a cancelled operation positively on its own date and
-- negatively on its cancellation's date, as the ledger does, so a closed period never changes.
CREATE VIEW operation_spans AS
    SELECT o.id, o.op_date AS effective_from, c.op_date AS effective_until
    FROM operations o LEFT JOIN operations c ON c.cancels_id = o.id;

-- Reports read entries and operations by date range. `(op_date, id)` also serves the paginated
-- operations list, ordered by date and id.
CREATE INDEX journal_entries_date ON journal_entries (entry_date);
CREATE INDEX operations_date ON operations (op_date, id);

-- Why an inventory adjustment line changed stock. NULL on every other line.
ALTER TABLE operation_lines ADD COLUMN adjustment_kind TEXT
    CHECK (adjustment_kind IN ('shrinkage', 'count'));

-- Adjustment lines written before this column existed get the kind their operation's journal
-- entry shows. This is a derived classification of what is already recorded, not a change to
-- any recorded amount, date or entry: the ledger already says where each adjustment posted, and
-- this only copies that onto the line. Shrinkage posts to Shrinkage; a count posts to Other
-- expenses or Other income. An entry that touches both cannot be split by line, so its lines stay
-- NULL ("unclassified").
UPDATE operation_lines
SET adjustment_kind = CASE
    WHEN EXISTS (
            SELECT 1 FROM operations o JOIN journal_lines l ON l.entry_id = o.journal_entry_id
            WHERE o.id = operation_lines.operation_id AND l.account_kind = 'system'
                  AND l.account_key = 'shrinkage')
         AND NOT EXISTS (
            SELECT 1 FROM operations o JOIN journal_lines l ON l.entry_id = o.journal_entry_id
            WHERE o.id = operation_lines.operation_id AND l.account_kind = 'system'
                  AND l.account_key IN ('other_expenses', 'other_income'))
        THEN 'shrinkage'
    WHEN EXISTS (
            SELECT 1 FROM operations o JOIN journal_lines l ON l.entry_id = o.journal_entry_id
            WHERE o.id = operation_lines.operation_id AND l.account_kind = 'system'
                  AND l.account_key IN ('other_expenses', 'other_income'))
         AND NOT EXISTS (
            SELECT 1 FROM operations o JOIN journal_lines l ON l.entry_id = o.journal_entry_id
            WHERE o.id = operation_lines.operation_id AND l.account_kind = 'system'
                  AND l.account_key = 'shrinkage')
        THEN 'count'
END
WHERE operation_id IN (SELECT id FROM operations WHERE kind = 'inventory_adjustment');
