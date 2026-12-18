-- Stock at a date (spec §7.7) sums, per inventory layer and per serial item, the consumptions and
-- cost adjustments that point at it. Without these indexes each of those correlated lookups scans
-- the whole table, so the inventory report grows with layers × consumptions.
CREATE INDEX inventory_consumptions_layer ON inventory_consumptions (layer_id);
CREATE INDEX cost_adjustments_layer ON cost_adjustments (layer_id);
CREATE INDEX cost_adjustments_serial ON cost_adjustments (serial_item_id);
