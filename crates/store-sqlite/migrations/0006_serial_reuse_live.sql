-- A serial number is held only by a unit that is in stock or sold. A unit returned to the
-- supplier or written off no longer holds it, so the same serial can be bought or counted in
-- again; `sold` keeps holding it because a customer return brings that same unit back to
-- `in_stock`. Cancelled units were already free. Every row that satisfied the old index
-- (all units that are not cancelled) satisfies this one, so nothing is rewritten.
DROP INDEX serial_items_live;

CREATE UNIQUE INDEX serial_items_live ON serial_items (product_id, serial)
    WHERE status IN ('in_stock', 'sold');
