//! Recipes: what a finished good is made of.
//!
//! The functions here are shared by the [`StoreTx`](gridflow_store::StoreTx) methods in `tx.rs`
//! and the [`Store`](gridflow_store::Store) ones. A recipe is read with its lines in one
//! statement, so a read always sees one version of it, even outside a transaction.
//!
//! Writes lock the products they name `FOR KEY SHARE`, in ascending id order, and then the recipe
//! row. That is the lock their foreign keys take anyway; taking it first and in order keeps a
//! recipe write from deadlocking with an operation, which locks products `FOR UPDATE` in the same
//! order, and makes each wait for the other. Two writes of one recipe do not exclude each other
//! there: they queue on the recipe row, and only then touch its lines. Each statement at READ
//! COMMITTED sees what was committed before it began, so the second one sees all the lines the
//! first one left.

use chrono::{DateTime, Utc};
use gridflow_core::Quantity;
use gridflow_store::{NewRecipe, Recipe, RecipeLine, StoreError};
use sqlx::error::ErrorKind;
use sqlx::{Executor, PgConnection, Postgres};
use uuid::Uuid;

use crate::{backend, is_violation, now};

struct RecipeRow {
    product_id: Uuid,
    yield_qty: i64,
    notes: String,
    updated_at: DateTime<Utc>,
    updated_by: Uuid,
    line_no: Option<i32>,
    input_product_id: Option<Uuid>,
    quantity: Option<i64>,
    unit: Option<String>,
}

impl RecipeRow {
    /// The line this row carries; `None` for the single row of a recipe without lines.
    fn line(&self) -> Option<RecipeLine> {
        Some(RecipeLine {
            line_no: self.line_no?,
            input_product_id: self.input_product_id?,
            quantity: Quantity::from_milli(self.quantity?),
            unit: self.unit.clone()?,
        })
    }
}

/// Groups rows that come recipe by recipe, each in line order.
fn into_recipes(rows: Vec<RecipeRow>) -> Vec<Recipe> {
    let mut recipes: Vec<Recipe> = Vec::new();
    for row in rows {
        let line = row.line();
        if recipes
            .last()
            .is_none_or(|last| last.product_id != row.product_id)
        {
            recipes.push(Recipe {
                product_id: row.product_id,
                yield_qty: Quantity::from_milli(row.yield_qty),
                notes: row.notes,
                lines: Vec::new(),
                updated_at: row.updated_at,
                updated_by: row.updated_by,
            });
        }
        if let (Some(recipe), Some(line)) = (recipes.last_mut(), line) {
            recipe.lines.push(line);
        }
    }
    recipes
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

/// Holds the products `FOR KEY SHARE` until the transaction ends and returns those that exist.
async fn share_products(conn: &mut PgConnection, ids: &[Uuid]) -> Result<Vec<Uuid>, StoreError> {
    sqlx::query_scalar!(
        "SELECT id FROM products WHERE id = ANY($1) ORDER BY id FOR KEY SHARE",
        ids
    )
    .fetch_all(conn)
    .await
    .map_err(backend)
}

/// Replaces the product's recipe. The transaction must run at READ COMMITTED.
pub(crate) async fn put_recipe(
    conn: &mut PgConnection,
    recipe: NewRecipe,
) -> Result<Recipe, StoreError> {
    let mut ids = vec![recipe.product_id];
    ids.extend(recipe.lines.iter().map(|line| line.input_product_id));
    let known = share_products(&mut *conn, &ids).await?;
    if !known.contains(&recipe.product_id) {
        return Err(unknown("the product"));
    }
    if ids.iter().any(|id| !known.contains(id)) {
        return Err(unknown("an input product"));
    }
    let updated_at = now();
    sqlx::query!(
        "INSERT INTO recipes (product_id, yield_qty, notes, updated_at, updated_by)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (product_id) DO UPDATE
         SET yield_qty = EXCLUDED.yield_qty, notes = EXCLUDED.notes,
             updated_at = EXCLUDED.updated_at, updated_by = EXCLUDED.updated_by",
        recipe.product_id,
        recipe.yield_qty.milli(),
        recipe.notes,
        updated_at,
        recipe.updated_by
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
             VALUES ($1, $2, $3, $4, $5)",
            recipe.product_id,
            line.line_no,
            line.input_product_id,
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

async fn delete_lines(conn: &mut PgConnection, product_id: Uuid) -> Result<(), StoreError> {
    sqlx::query!("DELETE FROM recipe_lines WHERE product_id = $1", product_id)
        .execute(conn)
        .await
        .map_err(backend)?;
    Ok(())
}

/// Deletes the product's recipe. The transaction must run at READ COMMITTED.
pub(crate) async fn delete_recipe(
    conn: &mut PgConnection,
    product_id: Uuid,
) -> Result<(), StoreError> {
    share_products(&mut *conn, &[product_id]).await?;
    // Before the lines: a concurrent `put_recipe` holds this row while it rewrites them.
    sqlx::query_scalar!(
        "SELECT product_id FROM recipes WHERE product_id = $1 FOR UPDATE",
        product_id
    )
    .fetch_optional(&mut *conn)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?;
    delete_lines(&mut *conn, product_id).await?;
    sqlx::query!("DELETE FROM recipes WHERE product_id = $1", product_id)
        .execute(conn)
        .await
        .map_err(backend)?;
    Ok(())
}

pub(crate) async fn fetch_recipe<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    product_id: Uuid,
) -> Result<Option<Recipe>, StoreError> {
    let rows = sqlx::query_as!(
        RecipeRow,
        r#"SELECT r.product_id, r.yield_qty, r.notes, r.updated_at, r.updated_by,
                  l.line_no AS "line_no?", l.input_product_id AS "input_product_id?",
                  l.quantity AS "quantity?", l.unit AS "unit?"
           FROM recipes r LEFT JOIN recipe_lines l ON l.product_id = r.product_id
           WHERE r.product_id = $1 ORDER BY l.line_no"#,
        product_id
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?;
    Ok(into_recipes(rows).pop())
}

pub(crate) async fn list_recipes<'e>(
    executor: impl Executor<'e, Database = Postgres>,
) -> Result<Vec<Recipe>, StoreError> {
    let rows = sqlx::query_as!(
        RecipeRow,
        r#"SELECT r.product_id, r.yield_qty, r.notes, r.updated_at, r.updated_by,
                  l.line_no AS "line_no?", l.input_product_id AS "input_product_id?",
                  l.quantity AS "quantity?", l.unit AS "unit?"
           FROM recipes r JOIN products p ON p.id = r.product_id
                LEFT JOIN recipe_lines l ON l.product_id = r.product_id
           ORDER BY p.name_key COLLATE "C", r.product_id, l.line_no"#
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?;
    Ok(into_recipes(rows))
}
