use uuid::Uuid;

use crate::{CoreError, Quantity, share};

/// What is left of one purchase layer of a product: goods not yet sold and the cost that goes
/// with them, in the base currency's minor units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layer {
    pub id: Uuid,
    pub qty_remaining: Quantity,
    pub cost_remaining: i64,
}

/// Goods taken from one layer and the cost they carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Take {
    pub layer_id: Uuid,
    pub qty: Quantity,
    pub cost: i64,
}

/// Takes `qty` from `layers`, oldest first; the caller passes them already in FIFO order. Layers
/// with nothing left are skipped.
///
/// A layer that is used up entirely gives up exactly its `cost_remaining`; the layer where the
/// take stops gives up [`share`]`(cost_remaining, taken, qty_remaining)`, so feeding what is left
/// of each layer back in never loses or invents a cent.
///
/// A `qty` that is not positive, or a layer with a negative quantity, is
/// [`CoreError::InvalidQuantity`]; asking for more than the layers hold is
/// [`CoreError::InsufficientStock`] carrying the total available; a total that does not fit in a
/// [`Quantity`] is [`CoreError::Overflow`].
pub fn take_fifo(layers: &[Layer], qty: Quantity) -> Result<Vec<Take>, CoreError> {
    if !qty.is_positive() {
        return Err(CoreError::InvalidQuantity);
    }
    let mut available = Quantity::ZERO;
    for layer in layers {
        if layer.qty_remaining.milli() < 0 {
            return Err(CoreError::InvalidQuantity);
        }
        available = available.checked_add(layer.qty_remaining)?;
    }
    if available < qty {
        return Err(CoreError::InsufficientStock { available });
    }

    let mut takes = Vec::new();
    let mut left = qty;
    for layer in layers
        .iter()
        .filter(|layer| layer.qty_remaining.is_positive())
    {
        if layer.qty_remaining <= left {
            takes.push(Take {
                layer_id: layer.id,
                qty: layer.qty_remaining,
                cost: layer.cost_remaining,
            });
            left = left.checked_sub(layer.qty_remaining)?;
        } else {
            takes.push(Take {
                layer_id: layer.id,
                qty: left,
                cost: share(layer.cost_remaining, left, layer.qty_remaining)?,
            });
            left = Quantity::ZERO;
        }
        if !left.is_positive() {
            break;
        }
    }
    Ok(takes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(milli: i64) -> Quantity {
        Quantity::from_milli(milli)
    }

    fn layer(n: u128, qty_milli: i64, cost: i64) -> Layer {
        Layer {
            id: Uuid::from_u128(n),
            qty_remaining: q(qty_milli),
            cost_remaining: cost,
        }
    }

    fn take(n: u128, qty_milli: i64, cost: i64) -> Take {
        Take {
            layer_id: Uuid::from_u128(n),
            qty: q(qty_milli),
            cost,
        }
    }

    #[test]
    fn fifo_takes_oldest_first_across_layers() {
        let layers = [layer(1, 5000, 2500), layer(2, 10_000, 12_000)];
        assert_eq!(
            take_fifo(&layers, q(8000)).unwrap(),
            vec![take(1, 5000, 2500), take(2, 3000, 3600)]
        );
    }

    #[test]
    fn fifo_partial_take_rounds_and_last_take_clears_cost() {
        let mut current = layer(1, 3000, 100);
        let mut costs = Vec::new();
        for _ in 0..3 {
            let takes = take_fifo(&[current], q(1000)).unwrap();
            assert_eq!(takes.len(), 1);
            costs.push(takes[0].cost);
            current = Layer {
                id: current.id,
                qty_remaining: current.qty_remaining.checked_sub(takes[0].qty).unwrap(),
                cost_remaining: current.cost_remaining - takes[0].cost,
            };
        }
        assert_eq!(costs, vec![33, 34, 33]);
        assert_eq!(costs.iter().sum::<i64>(), 100);
        assert_eq!(current.qty_remaining, Quantity::ZERO);
        assert_eq!(current.cost_remaining, 0);
    }

    #[test]
    fn fifo_rejects_more_than_available() {
        let layers = [layer(1, 2000, 100), layer(2, 2500, 200)];
        assert_eq!(
            take_fifo(&layers, q(5000)),
            Err(CoreError::InsufficientStock { available: q(4500) })
        );
    }

    #[test]
    fn fifo_handles_fractional_quantities() {
        let layers = [layer(1, 2500, 1000)];
        assert_eq!(take_fifo(&layers, q(750)).unwrap(), vec![take(1, 750, 300)]);
    }

    #[test]
    fn fifo_takes_a_whole_layer_at_exactly_its_cost() {
        let layers = [layer(1, 3000, 101), layer(2, 1000, 50)];
        assert_eq!(
            take_fifo(&layers, q(3000)).unwrap(),
            vec![take(1, 3000, 101)]
        );
    }

    #[test]
    fn fifo_skips_empty_layers() {
        let layers = [layer(1, 0, 0), layer(2, 1000, 70), layer(3, 0, 0)];
        assert_eq!(
            take_fifo(&layers, q(1000)).unwrap(),
            vec![take(2, 1000, 70)]
        );
    }

    #[test]
    fn fifo_stops_at_the_layer_that_covers_the_quantity() {
        let layers = [layer(1, 1000, 10), layer(2, 1000, 20), layer(3, 1000, 30)];
        let takes = take_fifo(&layers, q(1500)).unwrap();
        assert_eq!(takes, vec![take(1, 1000, 10), take(2, 500, 10)]);
    }

    #[test]
    fn fifo_reports_the_total_available_even_when_nothing_is_left() {
        assert_eq!(
            take_fifo(&[], q(1000)),
            Err(CoreError::InsufficientStock {
                available: Quantity::ZERO
            })
        );
        let layers = [layer(1, 0, 0)];
        assert_eq!(
            take_fifo(&layers, q(1)),
            Err(CoreError::InsufficientStock {
                available: Quantity::ZERO
            })
        );
    }

    #[test]
    fn fifo_rejects_zero_and_negative_quantities() {
        let layers = [layer(1, 5000, 2500)];
        assert_eq!(
            take_fifo(&layers, Quantity::ZERO),
            Err(CoreError::InvalidQuantity)
        );
        assert_eq!(take_fifo(&layers, q(-1)), Err(CoreError::InvalidQuantity));
        assert_eq!(
            take_fifo(&[], Quantity::ZERO),
            Err(CoreError::InvalidQuantity)
        );
    }

    #[test]
    fn fifo_rejects_a_negative_layer_quantity() {
        let layers = [layer(1, -1000, 0), layer(2, 5000, 100)];
        assert_eq!(take_fifo(&layers, q(1000)), Err(CoreError::InvalidQuantity));
    }

    #[test]
    fn fifo_takes_add_up_to_the_requested_quantity_and_the_layer_costs() {
        let layers = [layer(1, 3000, 100), layer(2, 7000, 1001), layer(3, 1500, 7)];
        let whole = take_fifo(&layers, q(11_500)).unwrap();
        assert_eq!(whole.iter().map(|t| t.qty.milli()).sum::<i64>(), 11_500);
        assert_eq!(whole.iter().map(|t| t.cost).sum::<i64>(), 1108);
        for requested in [1, 999, 3000, 3001, 10_000, 11_499] {
            let takes = take_fifo(&layers, q(requested)).unwrap();
            assert_eq!(takes.iter().map(|t| t.qty.milli()).sum::<i64>(), requested);
            assert!(takes.iter().all(|t| t.qty.is_positive()));
        }
    }

    #[test]
    fn fifo_overflowing_availability_is_an_error_not_a_panic() {
        let layers = [layer(1, i64::MAX, 1), layer(2, 1, 1)];
        assert_eq!(take_fifo(&layers, q(1)), Err(CoreError::Overflow));
    }

    #[test]
    fn fifo_negative_costs_prorate_with_the_same_rounding() {
        let layers = [layer(1, 3000, -100)];
        assert_eq!(
            take_fifo(&layers, q(1000)).unwrap(),
            vec![take(1, 1000, -33)]
        );
    }
}
