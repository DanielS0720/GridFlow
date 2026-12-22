//! The rules of what a finished good is made of, shared by its recipe and its production orders:
//! which products can be made, which can be used, and in which units.

use std::collections::{HashMap, HashSet};

use gridflow_core::{Quantity, Unit, convert_quantity, normalize_unit};
use gridflow_store::{Product, ProductKind};
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::document::{check_active, invalid};
use crate::validate;

/// The most inputs a recipe or a production order can have.
pub const MAX_INPUTS: usize = 100;

/// One input as a request or a stored recipe states it.
#[derive(Debug, Clone, Copy)]
pub struct InputLine<'a> {
    pub product_id: Uuid,
    pub quantity: Quantity,
    /// The unit `quantity` is in; `None` is the product's own.
    pub unit: Option<&'a str>,
}

/// An input that passed [`check_inputs`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedInput {
    pub product_id: Uuid,
    /// As stated, in `unit`.
    pub quantity: Quantity,
    /// The normalized text of the unit ([`normalize_unit`]).
    pub unit: String,
    /// The same quantity in the product's own unit, the one its stock is kept in.
    pub stock_quantity: Quantity,
}

/// Checks that there are 1 to [`MAX_INPUTS`] inputs of what the request is (`what`).
pub fn check_input_count(what: &str, count: usize) -> Result<(), ApiError> {
    if count == 0 || count > MAX_INPUTS {
        return invalid(&format!("each {what} needs 1 to {MAX_INPUTS} inputs"));
    }
    Ok(())
}

/// Only an active finished good without serial numbers can be made (owner decisions D5-A and
/// D10-A), in a positive `quantity` that is whole when the product is counted in pieces. `field`
/// is the name of the quantity in the request.
pub fn check_output(product: &Product, field: &str, quantity: Quantity) -> Result<(), ApiError> {
    check_active(product)?;
    if product.kind != ProductKind::FinishedGood {
        return invalid("only a finished good can be made");
    }
    if product.serial_tracked {
        return invalid("a serial-tracked product cannot be made");
    }
    if !quantity.is_positive() {
        return invalid(&format!("{field} must be positive"));
    }
    if Unit::parse(&product.unit) == Some(Unit::Piece) && !quantity.is_whole() {
        return invalid(&format!(
            "{field} must be whole for a product counted in pieces"
        ));
    }
    Ok(())
}

/// Checks the inputs that `output_id` is made of, in order, against `products`, which holds the
/// products they name by id; one it does not hold does not exist. Each input is an active raw
/// material or finished good (owner decision D5-A) without serial numbers (D10-A), is not the
/// output itself and appears once, in a positive quantity whose unit converts exactly into the
/// product's own. Every error is a `422` that names its line.
pub fn check_inputs(
    output_id: Uuid,
    lines: &[InputLine<'_>],
    products: &HashMap<Uuid, Product>,
) -> Result<Vec<CheckedInput>, ApiError> {
    let mut seen = HashSet::new();
    lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            check_input(output_id, line, products, &mut seen).map_err(|error| error.at_line(index))
        })
        .collect()
}

fn check_input(
    output_id: Uuid,
    line: &InputLine<'_>,
    products: &HashMap<Uuid, Product>,
    seen: &mut HashSet<Uuid>,
) -> Result<CheckedInput, ApiError> {
    let Some(product) = products.get(&line.product_id) else {
        return invalid("product_id does not exist");
    };
    if product.id == output_id {
        return invalid("a product cannot be an input of itself");
    }
    if !seen.insert(product.id) {
        return invalid("each input can appear only once");
    }
    check_active(product)?;
    if !matches!(
        product.kind,
        ProductKind::RawMaterial | ProductKind::FinishedGood
    ) {
        return invalid("each input must be a raw material or a finished good");
    }
    if product.serial_tracked {
        return invalid("a serial-tracked product cannot be an input");
    }
    if !line.quantity.is_positive() {
        return invalid("each input's quantity must be positive");
    }
    let unit = match line.unit {
        Some(raw) => validate::unit(raw)?,
        None => product.unit.clone(),
    };
    Ok(CheckedInput {
        product_id: product.id,
        quantity: line.quantity,
        stock_quantity: convert_quantity(line.quantity, &unit, &product.unit)?,
        unit: normalize_unit(&unit),
    })
}
