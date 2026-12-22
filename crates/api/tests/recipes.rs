mod common;

use common::{TestApp, assert_error, created, engines, get, patch, put};
use gridflow_api::routes::recipes::{
    PutRecipeRequest, RecipeLineRequest, RecipeResponse, RecipesResponse,
};
use gridflow_core::Quantity;
use serde_json::{Value, json};
use uuid::Uuid;

async fn add(app: &TestApp, token: &str, name: &str, kind: &str, unit: &str) -> String {
    let body = json!({ "name": name, "kind": kind, "unit": unit });
    let product = created(app, "/products", token, "product", &body).await;
    product["id"].as_str().unwrap().to_owned()
}

async fn add_serial(app: &TestApp, token: &str, name: &str, kind: &str) -> String {
    let body = json!({ "name": name, "kind": kind, "unit": "pza", "serial_tracked": true });
    let product = created(app, "/products", token, "product", &body).await;
    product["id"].as_str().unwrap().to_owned()
}

async fn add_inactive(app: &TestApp, token: &str, name: &str, kind: &str) -> String {
    let id = add(app, token, name, kind, "pza").await;
    let off = json!({ "active": false });
    let (status, body) = patch(app, &format!("/products/{id}"), token, &off).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    id
}

fn line(product_id: &str, quantity: &str, unit: &str) -> Value {
    json!({ "product_id": product_id, "quantity": quantity, "unit": unit })
}

fn recipe(yield_quantity: &str, lines: &[Value]) -> Value {
    json!({ "yield_quantity": yield_quantity, "lines": lines })
}

fn path(product_id: &str) -> String {
    format!("/products/{product_id}/recipe")
}

async fn saved(app: &TestApp, token: &str, product_id: &str, body: &Value) -> Value {
    let (status, mut body) = put(app, &path(product_id), token, body).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["recipe"].take()
}

async fn refused(app: &TestApp, token: &str, id: &str, body: &Value, line: Option<u64>) -> String {
    let (status, answer) = put(app, &path(id), token, body).await;
    assert_eq!(status, 422, "{}: {body} -> {answer}", app.engine);
    assert_eq!(answer["code"], "validation_error", "{answer}");
    assert_eq!(
        answer["details"]["line"].as_u64(),
        line,
        "{}: {body} -> {answer}",
        app.engine
    );
    answer["message"].as_str().unwrap().to_owned()
}

async fn delete(app: &TestApp, product_id: &str, token: &str) -> u16 {
    app.client
        .delete(app.url(&format!("/api/v1{}", path(product_id))))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

fn input(id: &str, quantity: &str, unit: Option<&str>) -> RecipeLineRequest {
    RecipeLineRequest {
        product_id: id.parse().unwrap(),
        quantity: Quantity::parse(quantity).unwrap(),
        unit: unit.map(str::to_owned),
    }
}

fn shown(
    line_no: i32,
    id: &str,
    name: &str,
    (quantity, unit): (&str, &str),
    (stock_quantity, stock_unit): (&str, &str),
) -> Value {
    json!({
        "line_no": line_no,
        "product_id": id,
        "name": name,
        "quantity": quantity,
        "unit": unit,
        "stock_quantity": stock_quantity,
        "stock_unit": stock_unit,
    })
}

#[tokio::test]
async fn put_and_get_recipe() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel de vainilla", "finished_good", "pza").await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        let sugar = add(&app, &token, "Azúcar", "raw_material", "kilo").await;
        let egg = add(&app, &token, "Huevo", "raw_material", "pza").await;
        let butter = add(&app, &token, "Mantequilla", "raw_material", "g").await;
        let milk = add(&app, &token, "Leche", "raw_material", "L").await;
        let request = PutRecipeRequest {
            yield_quantity: Quantity::parse("2").unwrap(),
            notes: Some(" Hornear 40 min ".into()),
            lines: vec![
                input(&flour, "500", Some("g")),
                input(&sugar, "400", Some(" Gramos ")),
                input(&egg, "6", None),
                input(&butter, "0.25", Some("Kilos")),
                input(&milk, "250", Some("ml")),
            ],
        };
        let put = saved(
            &app,
            &token,
            &cake,
            &serde_json::to_value(&request).unwrap(),
        )
        .await;
        let (status, body) = get(&app, &path(&cake), &token).await;
        assert_eq!(status, 200, "{}: {body}", app.engine);
        assert_eq!(body["recipe"], put, "{}", app.engine);
        let typed: RecipeResponse = serde_json::from_value(body.clone()).unwrap();
        assert_eq!(serde_json::to_value(&typed).unwrap(), body);

        let (_, me) = get(&app, "/auth/me", &token).await;
        assert_eq!(put["updated_by"], me["user"]["id"]);
        assert_eq!(put["product_id"], cake.as_str());
        assert_eq!(put["name"], "Pastel de vainilla");
        assert_eq!(put["unit"], "pza");
        assert_eq!(put["yield_quantity"], "2");
        assert_eq!(put["notes"], "Hornear 40 min");
        assert_eq!(
            put["lines"],
            json!([
                shown(0, &flour, "Harina", ("500", "g"), ("0.5", "kg")),
                shown(1, &sugar, "Azúcar", ("400", "g"), ("0.4", "kilo")),
                shown(2, &egg, "Huevo", ("6", "pza"), ("6", "pza")),
                shown(3, &butter, "Mantequilla", ("0.25", "kg"), ("250", "g")),
                shown(4, &milk, "Leche", ("250", "mL"), ("0.25", "L")),
            ]),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn put_replaces() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let frosting = add(&app, &token, "Betún", "finished_good", "kilo").await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        let mut first = recipe("2", &[line(&flour, "500", "g"), line(&frosting, "1", "kg")]);
        first["notes"] = json!("Primera");
        saved(&app, &token, &cake, &first).await;
        let without_unit = json!({ "product_id": frosting, "quantity": "0.3" });
        saved(&app, &token, &cake, &recipe("1", &[without_unit])).await;
        let (_, body) = get(&app, &path(&cake), &token).await;
        assert_eq!(body["recipe"]["yield_quantity"], "1", "{}", app.engine);
        assert_eq!(body["recipe"]["notes"], "", "{}", app.engine);
        assert_eq!(
            body["recipe"]["lines"],
            json!([shown(0, &frosting, "Betún", ("0.3", "kg"), ("0.3", "kilo"))]),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn recipe_needs_a_finished_good() {
    for app in engines().await {
        let token = app.owner_token().await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        let sugar = add(&app, &token, "Azúcar", "raw_material", "kg").await;
        let resale = add(&app, &token, "Vela", "resale", "pza").await;
        let serial = add_serial(&app, &token, "Pastel numerado", "finished_good").await;
        let inactive = add_inactive(&app, &token, "Pastel viejo", "finished_good").await;
        let unknown = Uuid::now_v7().to_string();
        let body = recipe("1", &[line(&flour, "1", "kg")]);
        for (id, reason) in [
            (&resale, "finished good"),
            (&sugar, "finished good"),
            (&serial, "serial-tracked"),
            (&inactive, "active"),
            (&unknown, "does not exist"),
        ] {
            let message = refused(&app, &token, id, &body, None).await;
            assert!(message.contains(reason), "{message}");
        }
    }
}

#[tokio::test]
async fn yield_notes_and_line_count_are_checked() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "Pieza").await;
        let frosting = add(&app, &token, "Betún", "finished_good", "kg").await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        let one = [line(&flour, "1", "kg")];
        let mut long_notes = recipe("1", &one);
        long_notes["notes"] = json!("x".repeat(501));
        let too_many = vec![one[0].clone(); 101];
        for (body, reason) in [
            (recipe("0", &one), "yield_quantity"),
            (recipe("1.5", &one), "yield_quantity"),
            (recipe("1", &[]), "1 to 100"),
            (recipe("1", &too_many), "1 to 100"),
            (long_notes, "notes"),
        ] {
            let message = refused(&app, &token, &cake, &body, None).await;
            assert!(message.contains(reason), "{message}");
        }
        saved(&app, &token, &frosting, &recipe("1.5", &one)).await;
    }
}

#[tokio::test]
async fn inputs_follow_d5() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        let service = add(&app, &token, "Envío", "service", "pza").await;
        let resale = add(&app, &token, "Vela", "resale", "pza").await;
        let inactive = add_inactive(&app, &token, "Margarina", "raw_material").await;
        let unknown = Uuid::now_v7().to_string();
        for (second, reason) in [
            (line(&service, "1", "pza"), "raw material"),
            (line(&resale, "1", "pza"), "raw material"),
            (line(&cake, "1", "pza"), "itself"),
            (line(&inactive, "1", "pza"), "active"),
            (line(&unknown, "1", "pza"), "does not exist"),
            (line(&flour, "200", "g"), "only once"),
        ] {
            let body = recipe("1", &[line(&flour, "1", "kg"), second]);
            let message = refused(&app, &token, &cake, &body, Some(1)).await;
            assert!(message.contains(reason), "{message}");
        }
        let zero = recipe("1", &[line(&flour, "0", "kg")]);
        let message = refused(&app, &token, &cake, &zero, Some(0)).await;
        assert!(message.contains("positive"), "{message}");
        let answer = get(&app, &path(&cake), &token).await;
        assert_error(&app, answer, 404, "not_found");
    }
}

#[tokio::test]
async fn inexact_unit_is_422_on_its_line() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        let body = recipe("1", &[line(&flour, "2.5", "g")]);
        let message = refused(&app, &token, &cake, &body, Some(0)).await;
        assert!(message.contains("exactly"), "{message}");
    }
}

#[tokio::test]
async fn incompatible_unit_is_422() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let egg = add(&app, &token, "Huevo", "raw_material", "pza").await;
        for (unit, reason) in [
            ("g", "cannot be converted"),
            ("charola", "cannot be converted"),
            ("", "unit must be"),
            ("  ", "unit must be"),
        ] {
            let body = recipe("1", &[line(&egg, "500", unit)]);
            let message = refused(&app, &token, &cake, &body, Some(0)).await;
            assert!(message.contains(reason), "{message}");
        }
    }
}

#[tokio::test]
async fn serial_input_is_422() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let topper = add_serial(&app, &token, "Adorno", "raw_material").await;
        let body = recipe("1", &[line(&topper, "1", "pza")]);
        let message = refused(&app, &token, &cake, &body, Some(0)).await;
        assert!(message.contains("serial-tracked"), "{message}");
    }
}

#[tokio::test]
async fn viewer_reads_but_cannot_write() {
    for app in engines().await {
        let bookkeeper = app.bookkeeper_token().await;
        let viewer = app.viewer_token().await;
        let cake = add(&app, &bookkeeper, "Pastel", "finished_good", "pza").await;
        let flour = add(&app, &bookkeeper, "Harina", "raw_material", "kg").await;
        let body = recipe("1", &[line(&flour, "1", "kg")]);
        saved(&app, &bookkeeper, &cake, &body).await;
        assert_eq!(get(&app, "/recipes", &viewer).await.0, 200);
        let answer = put(&app, &path(&cake), &viewer, &body).await;
        assert_error(&app, answer, 403, "forbidden");
        assert_eq!(delete(&app, &cake, &viewer).await, 403);
        assert_eq!(get(&app, &path(&cake), &viewer).await.0, 200);
    }
}

#[tokio::test]
async fn delete_then_404() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        saved(
            &app,
            &token,
            &cake,
            &recipe("1", &[line(&flour, "1", "kg")]),
        )
        .await;
        assert_eq!(delete(&app, &cake, &token).await, 204, "{}", app.engine);
        let answer = get(&app, &path(&cake), &token).await;
        assert_error(&app, answer, 404, "not_found");
        assert_eq!(delete(&app, &cake, &token).await, 404, "{}", app.engine);
    }
}

#[tokio::test]
async fn list_recipes() {
    for app in engines().await {
        let token = app.owner_token().await;
        let answer = get(&app, "/recipes", &token).await;
        assert_eq!(answer, (200, json!({ "recipes": [] })), "{}", app.engine);
        let cake = add(&app, &token, "pastel", "finished_good", "pza").await;
        let frosting = add(&app, &token, "Betún", "finished_good", "kg").await;
        let sugar = add(&app, &token, "Azúcar", "raw_material", "kg").await;
        let lines = [line(&frosting, "300", "g"), line(&sugar, "400", "g")];
        let cake = saved(&app, &token, &cake, &recipe("2", &lines)).await;
        let lines = [line(&sugar, "1", "kg")];
        let frosting = saved(&app, &token, &frosting, &recipe("1.5", &lines)).await;
        let (status, body) = get(&app, "/recipes", &token).await;
        assert_eq!(status, 200, "{}: {body}", app.engine);
        assert_eq!(body["recipes"], json!([frosting, cake]), "{}", app.engine);
        let typed: RecipesResponse = serde_json::from_value(body.clone()).unwrap();
        assert_eq!(serde_json::to_value(&typed).unwrap(), body);
    }
}

#[tokio::test]
async fn recipes_are_read_after_their_products_change() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        let lines = [line(&flour, "500", "g")];
        let mut expected = saved(&app, &token, &cake, &recipe("2", &lines)).await;
        expected["lines"][0]["name"] = json!("Harina de trigo");
        for (id, change) in [
            (&flour, json!({ "name": "Harina de trigo" })),
            (&flour, json!({ "active": false })),
            (&cake, json!({ "active": false })),
        ] {
            let (status, body) = patch(&app, &format!("/products/{id}"), &token, &change).await;
            assert_eq!(status, 200, "{}: {body}", app.engine);
            let answer = get(&app, &path(&cake), &token).await;
            assert_eq!(
                answer,
                (200, json!({ "recipe": expected })),
                "{}",
                app.engine
            );
            let answer = get(&app, "/recipes", &token).await;
            assert_eq!(
                answer,
                (200, json!({ "recipes": [expected] })),
                "{}",
                app.engine
            );
        }
    }
}

#[tokio::test]
async fn recipes_need_a_signed_in_user() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cake = add(&app, &token, "Pastel", "finished_good", "pza").await;
        let flour = add(&app, &token, "Harina", "raw_material", "kg").await;
        let body = recipe("1", &[line(&flour, "1", "kg")]);
        for answer in [
            get(&app, "/recipes", "not-a-token").await,
            get(&app, &path(&cake), "not-a-token").await,
            put(&app, &path(&cake), "not-a-token", &body).await,
        ] {
            assert_error(&app, answer, 401, "unauthenticated");
        }
        assert_eq!(delete(&app, &cake, "not-a-token").await, 401);
    }
}

#[tokio::test]
async fn the_openapi_document_describes_recipes() {
    for app in engines().await {
        let (_, document) = get(&app, "/openapi.json", "").await;
        let list = &document["paths"]["/api/v1/recipes"];
        let one = &document["paths"]["/api/v1/products/{id}/recipe"];
        for (operation, statuses) in [
            (&list["get"], vec!["200", "401", "409", "500"]),
            (&one["get"], vec!["200", "401", "404", "409", "422", "500"]),
            (&one["put"], vec!["200", "401", "403", "409", "422", "500"]),
            (
                &one["delete"],
                vec!["204", "401", "403", "404", "409", "422", "500"],
            ),
        ] {
            assert_eq!(operation["tags"], json!(["recipes"]), "{}", app.engine);
            assert_eq!(operation["security"], json!([{ "bearer": [] }]));
            for status in statuses {
                assert!(operation["responses"][status].is_object(), "{status}");
            }
        }
        let tags = document["tags"].as_array().unwrap();
        assert!(tags.iter().any(|tag| tag["name"] == "recipes"));
    }
}
