use serde_json::{Value, json};

use super::{TestApp, account, created, put};

pub struct Bakery {
    pub cake: String,
    pub flour: String,
    pub sugar: String,
    pub egg: String,
    pub butter: String,
    pub milk: String,
}

impl Bakery {
    pub fn products(&self) -> [&str; 6] {
        [
            &self.cake,
            &self.flour,
            &self.sugar,
            &self.egg,
            &self.butter,
            &self.milk,
        ]
    }
}

pub async fn add(app: &TestApp, token: &str, name: &str, kind: &str, unit: &str) -> String {
    let body = json!({ "name": name, "kind": kind, "unit": unit });
    let product = created(app, "/products", token, "product", &body).await;
    product["id"].as_str().unwrap().to_owned()
}

pub fn input(product_id: &str, quantity: &str, unit: &str) -> Value {
    json!({ "product_id": product_id, "quantity": quantity, "unit": unit })
}

pub async fn buy(app: &TestApp, token: &str, goods: &[(&str, &str, i64)]) {
    let bank = account(app, token, "Banco", "MXN").await;
    let lines: Vec<Value> = goods
        .iter()
        .map(|(id, quantity, unit_price)| {
            json!({
                "product_id": id, "quantity": quantity, "unit_price": unit_price, "tax": "exempt",
            })
        })
        .collect();
    let body = json!({
        "date": "2027-01-04",
        "currency": "MXN",
        "payment": { "type": "cash", "money_account_id": bank },
        "lines": lines,
    });
    created(app, "/purchases", token, "operation", &body).await;
}

pub async fn save_recipe(
    app: &TestApp,
    token: &str,
    id: &str,
    yield_quantity: &str,
    lines: &[Value],
) {
    let body = json!({ "yield_quantity": yield_quantity, "lines": lines });
    let (status, body) = put(app, &format!("/products/{id}/recipe"), token, &body).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
}

pub async fn bakery(app: &TestApp, token: &str) -> Bakery {
    let bakery = Bakery {
        cake: add(app, token, "Pastel de vainilla", "finished_good", "pza").await,
        flour: add(app, token, "Harina", "raw_material", "kg").await,
        sugar: add(app, token, "Azúcar", "raw_material", "kg").await,
        egg: add(app, token, "Huevo", "raw_material", "pza").await,
        butter: add(app, token, "Mantequilla", "raw_material", "g").await,
        milk: add(app, token, "Leche", "raw_material", "L").await,
    };
    let lines = [
        input(&bakery.flour, "500", "g"),
        input(&bakery.sugar, "400", "g"),
        input(&bakery.egg, "6", "pza"),
        input(&bakery.butter, "0.25", "kg"),
        input(&bakery.milk, "250", "mL"),
    ];
    save_recipe(app, token, &bakery.cake, "2", &lines).await;
    let goods = [
        (bakery.flour.as_str(), "25", 1_800),
        (bakery.sugar.as_str(), "10", 2_600),
        (bakery.egg.as_str(), "180", 300),
        (bakery.butter.as_str(), "2000", 22),
        (bakery.milk.as_str(), "12", 2_800),
    ];
    buy(app, token, &goods).await;
    bakery
}
