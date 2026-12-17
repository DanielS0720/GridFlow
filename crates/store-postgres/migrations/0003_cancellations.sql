CREATE TABLE cost_adjustments (
    operation_id UUID NOT NULL REFERENCES operations (id),
    layer_id UUID REFERENCES inventory_layers (id),
    serial_item_id UUID REFERENCES serial_items (id),
    amount BIGINT NOT NULL CHECK (amount > 0),
    CHECK ((layer_id IS NULL) <> (serial_item_id IS NULL))
);

CREATE INDEX cost_adjustments_operation ON cost_adjustments (operation_id);
CREATE INDEX inventory_layers_operation ON inventory_layers (operation_id);
CREATE INDEX serial_movements_operation ON serial_movements (operation_id);
CREATE INDEX settlements_operation ON settlements (operation_id);
CREATE INDEX money_movements_operation ON money_movements (operation_id);
