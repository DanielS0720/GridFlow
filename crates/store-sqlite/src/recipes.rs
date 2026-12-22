//! Recipes: what a finished good is made of.
//!
//! The functions here are shared by the [`StoreTx`](gridflow_store::StoreTx) methods in `tx.rs`
//! and the [`Store`](gridflow_store::Store) ones. A recipe is read with its lines in one
//! statement, so a read always sees one version of it, even outside a transaction. Writes run in
//! a transaction that holds the database write lock from its start, so they never overlap.

use gridflow_core::Quantity;
use gridflow_store::{NewRecipe, Recipe, RecipeLine, StoreError};
use sqlx::error::ErrorKind;
use sqlx::{Executor, Sqlite, SqliteConnection};
use uuid::Uuid;
use uuid::fmt::Hyphenated;

use crate::{backend, decode_timestamp, encode_timestamp, is_violation, now};

struct RecipeRow {
    product_id: Hyphenated,
    yield_qty: i64,
    notes: String,
    updated_at: String,
    updated_by: Hyphenated,
    line_no: Option<i32>,
    input_product_id: Option<Hyphenated>,
    quantity: Option<i64>,
    unit: Option<String>,
}

impl RecipeRow {
    /// The line this row carries; `None` for the single row of a recipe without lines.
    fn line(&self) -> Option<RecipeLine> {
        Some(RecipeLine {
            line_no: self.line_no?,
            input_product_id: self.input_product_id?.into_uuid(),
            quantity: Quantity::from_milli(self.quantity?),
            unit: self.unit.clone()?,
        })
    }
}

/// Groups rows that come recipe by recipe, each in line order.
fn into_recipes(rows: Vec<RecipeRow>) -> Result<Vec<Recipe>, StoreError> {
    let mut recipes: Vec<Recipe> = Vec::new();
    for row in rows {
        let line = row.line();
        let product_id = row.product_id.into_uuid();
        if recipes
            .last()
            .is_none_or(|last| last.product_id != product_id)
        {
            recipes.push(Recipe {
                product_id,
                yield_qty: Quantity::from_milli(row.yield_qty),
                notes: row.notes,
                lines: Vec::new(),
                updated_at: decode_timestamp(&row.updated_at)?,
                updated_by: row.updated_by.into_uuid(),
            });
        }
        if let (Some(recipe), Some(line)) = (recipes.last_mut(), line) {
            recipe.lines.push(line);
        }
    }
    Ok(recipes)
}

fn unknown(what: &str) -> StoreError {
    StoreError::Invalid(format!("{what} does not exist"))
}

/// A write that names a missing row fails with `Invalid` naming `reference`, and one that breaks
/// a quantity check with `Invalid` too.
fn recipe_write_error(reference: &'static str) -> impl Fn(sqlx::Error) -> StoreError {
    move |error| {
        if is_violation(&error, ErrorKind::ForeignKeyViolation) {
            unknown(reference)
        } else if is_violation(&error, ErrorKind::CheckViolation) {
            StoreError::Invalid("recipe quantities must be positive".to_owned())
        } else {
            backend(error)
        }
    }
}

/// Replaces the product's recipe.
pub(crate) async fn put_recipe(
    conn: &mut SqliteConnection,
    recipe: NewRecipe,
) -> Result<Recipe, StoreError> {
    let known = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM products WHERE id = ?) AS "known!: bool""#,
        recipe.product_id.hyphenated()
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(backend)?;
    if !known {
        return Err(unknown("the product"));
    }
    let updated_at = now();
    let updated_text = encode_timestamp(updated_at)?;
    sqlx::query!(
        "INSERT INTO recipes (product_id, yield_qty, notes, updated_at, updated_by)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (product_id) DO UPDATE
         SET yield_qty = excluded.yield_qty, notes = excluded.notes,
             updated_at = excluded.updated_at, updated_by = excluded.updated_by",
        recipe.product_id.hyphenated(),
        recipe.yield_qty.milli(),
        recipe.notes,
        updated_text,
        recipe.updated_by.hyphenated()
    )
    .execute(&mut *conn)
    .await
    .map_err(recipe_write_error("the user"))?;
    delete_lines(&mut *conn, recipe.product_id).await?;
    let lines: Vec<RecipeLine> = (0_i32..)
        .zip(recipe.lines)
        .map(|(line_no, line)| RecipeLine { line_no, ..line })
        .collect();
    for line in &lines {
        sqlx::query!(
            "INSERT INTO recipe_lines (product_id, line_no, input_product_id, quantity, unit)
             VALUES (?, ?, ?, ?, ?)",
            recipe.product_id.hyphenated(),
            line.line_no,
            line.input_product_id.hyphenated(),
            line.quantity.milli(),
            line.unit
        )
        .execute(&mut *conn)
        .await
        .map_err(recipe_write_error("an input product"))?;
    }
    Ok(Recipe {
        product_id: recipe.product_id,
        yield_qty: recipe.yield_qty,
        notes: recipe.notes,
        lines,
        updated_at,
        updated_by: recipe.updated_by,
    })
}

async fn delete_lines(conn: &mut SqliteConnection, product_id: Uuid) -> Result<(), StoreError> {
    sqlx::query!(
        "DELETE FROM recipe_lines WHERE product_id = ?",
        product_id.hyphenated()
    )
    .execute(conn)
    .await
    .map_err(backend)?;
    Ok(())
}

/// Deletes the product's recipe.
pub(crate) async fn delete_recipe(
    conn: &mut SqliteConnection,
    product_id: Uuid,
) -> Result<(), StoreError> {
    delete_lines(&mut *conn, product_id).await?;
    let result = sqlx::query!(
        "DELETE FROM recipes WHERE product_id = ?",
        product_id.hyphenated()
    )
    .execute(conn)
    .await
    .map_err(backend)?;
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

pub(crate) async fn fetch_recipe<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    product_id: Uuid,
) -> Result<Option<Recipe>, StoreError> {
    let rows = sqlx::query_as!(
        RecipeRow,
        r#"SELECT r.product_id AS "product_id!: Hyphenated", r.yield_qty AS "yield_qty!: i64",
                  r.notes AS "notes!", r.updated_at AS "updated_at!",
                  r.updated_by AS "updated_by!: Hyphenated", l.line_no AS "line_no?: i32",
                  l.input_product_id AS "input_product_id?: Hyphenated",
                  l.quantity AS "quantity?: i64", l.unit AS "unit?"
           FROM recipes r LEFT JOIN recipe_lines l ON l.product_id = r.product_id
           WHERE r.product_id = ? ORDER BY l.line_no"#,
        product_id.hyphenated()
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?;
    Ok(into_recipes(rows)?.pop())
}

pub(crate) async fn list_recipes<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
) -> Result<Vec<Recipe>, StoreError> {
    let rows = sqlx::query_as!(
        RecipeRow,
        r#"SELECT r.product_id AS "product_id!: Hyphenated", r.yield_qty AS "yield_qty!: i64",
                  r.notes AS "notes!", r.updated_at AS "updated_at!",
                  r.updated_by AS "updated_by!: Hyphenated", l.line_no AS "line_no?: i32",
                  l.input_product_id AS "input_product_id?: Hyphenated",
                  l.quantity AS "quantity?: i64", l.unit AS "unit?"
           FROM recipes r JOIN products p ON p.id = r.product_id
                LEFT JOIN recipe_lines l ON l.product_id = r.product_id
           ORDER BY p.name_key, r.product_id, l.line_no"#
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?;
    into_recipes(rows)
}
