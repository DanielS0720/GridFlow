mod common;

use std::io::Cursor;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use common::{TestApp, assert_error, engines, get, spawn_app};
use reqwest::header::HeaderMap;
use serde_json::{Value, json};

const MIB: usize = 1_048_576;

async fn put_profile(app: &TestApp, token: &str, body: &Value) -> (u16, Value) {
    let response = app
        .client
        .put(app.url("/api/v1/business-profile"))
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}

async fn put_logo(app: &TestApp, token: &str, content_type: &str, bytes: Vec<u8>) -> (u16, Value) {
    let response = app
        .client
        .put(app.url("/api/v1/business-profile/logo"))
        .bearer_auth(token)
        .header("content-type", content_type)
        .body(bytes)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let body = response.bytes().await.unwrap();
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    (status, body)
}

async fn get_logo(app: &TestApp, token: &str) -> (u16, HeaderMap, Vec<u8>) {
    let response = app
        .client
        .get(app.url("/api/v1/business-profile/logo"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    (status, headers, response.bytes().await.unwrap().to_vec())
}

async fn delete_logo(app: &TestApp, token: &str) -> u16 {
    app.client
        .delete(app.url("/api/v1/business-profile/logo"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

async fn stored_svg(app: &TestApp, token: &str, svg: &str) -> String {
    let (status, body) = put_logo(app, token, "image/svg+xml", svg.as_bytes().to_vec()).await;
    assert_eq!(status, 204, "{}: {body}", app.engine);
    let (status, headers, bytes) = get_logo(app, token).await;
    assert_eq!(status, 200, "{}", app.engine);
    assert_eq!(headers["content-type"], "image/svg+xml", "{}", app.engine);
    String::from_utf8(bytes).unwrap()
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(width, height, image::Rgba([21, 101, 192, 255]));
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([31, 41, 55]));
    let mut bytes = Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .unwrap();
    bytes.into_inner()
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut chunk = b"IHDR".to_vec();
    chunk.extend_from_slice(&width.to_be_bytes());
    chunk.extend_from_slice(&height.to_be_bytes());
    chunk.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut bytes = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];
    bytes.extend_from_slice(&13_u32.to_be_bytes());
    bytes.extend_from_slice(&chunk);
    bytes.extend_from_slice(&crc32(&chunk).to_be_bytes());
    bytes
}

fn full_profile() -> Value {
    json!({
        "legal_name": "  Acme Supplies S.A. de C.V.  ",
        "tax_id": "ASU010101AB1",
        "address": "Av. Reforma 222, Ciudad de México",
        "phone": "+52 55 1234 5678",
        "email": "hola@acme.example",
        "website": "https://acme.example",
        "brand_primary": "#0a1b2c",
        "brand_secondary": "#ABCDEF",
        "brand_accent": "#00ff7f",
    })
}

#[tokio::test]
async fn owner_sets_profile_and_colours() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let viewer = app.viewer_token().await;
        let (status, shown) = get(&app, "/business-profile", &viewer).await;
        assert_eq!(status, 200, "{}: {shown}", app.engine);
        assert_eq!(
            shown,
            json!({
                "business_name": "Acme Supplies",
                "legal_name": null,
                "tax_id": null,
                "address": null,
                "phone": null,
                "email": null,
                "website": null,
                "brand_primary": "#1F2937",
                "brand_secondary": "#4B5563",
                "brand_accent": "#1565C0",
                "has_logo": false,
            }),
            "{}",
            app.engine
        );

        let (status, shown) = put_profile(&app, &owner, &full_profile()).await;
        assert_eq!(status, 200, "{}: {shown}", app.engine);
        let expected = json!({
            "business_name": "Acme Supplies",
            "legal_name": "Acme Supplies S.A. de C.V.",
            "tax_id": "ASU010101AB1",
            "address": "Av. Reforma 222, Ciudad de México",
            "phone": "+52 55 1234 5678",
            "email": "hola@acme.example",
            "website": "https://acme.example",
            "brand_primary": "#0A1B2C",
            "brand_secondary": "#ABCDEF",
            "brand_accent": "#00FF7F",
            "has_logo": false,
        });
        assert_eq!(shown, expected, "{}", app.engine);
        let (_, read) = get(&app, "/business-profile", &viewer).await;
        assert_eq!(read, expected, "{}", app.engine);

        let cleared = json!({
            "legal_name": "   ",
            "brand_primary": "#111111",
            "brand_secondary": "#222222",
            "brand_accent": "#333333",
        });
        let (status, shown) = put_profile(&app, &owner, &cleared).await;
        assert_eq!(status, 200, "{}: {shown}", app.engine);
        for field in [
            "legal_name",
            "tax_id",
            "address",
            "phone",
            "email",
            "website",
        ] {
            assert_eq!(shown[field], Value::Null, "{} {field}", app.engine);
        }
        assert_eq!(shown["brand_primary"], "#111111", "{}", app.engine);
    }
}

#[tokio::test]
async fn bad_colour_422() {
    for app in engines().await {
        let owner = app.owner_token().await;
        for colour in [
            "1F2937", "#1F293", "#1F29377", "#GGGGGG", "red", "", " #1F2937",
        ] {
            let mut body = full_profile();
            body["brand_accent"] = json!(colour);
            assert_error(
                &app,
                put_profile(&app, &owner, &body).await,
                422,
                "validation_error",
            );
        }
        let mut missing = full_profile();
        missing.as_object_mut().unwrap().remove("brand_primary");
        assert_error(
            &app,
            put_profile(&app, &owner, &missing).await,
            422,
            "validation_error",
        );
        let (_, shown) = get(&app, "/business-profile", &owner).await;
        assert_eq!(shown["brand_accent"], "#1565C0", "{}", app.engine);
    }
}

#[tokio::test]
async fn text_limits_count_characters_after_trimming() {
    let app = spawn_app().await;
    let owner = app.owner_token().await;
    let mut body = full_profile();
    body["legal_name"] = json!(format!("  {}  ", "ñ".repeat(200)));
    body["address"] = json!("á".repeat(500));
    let (status, shown) = put_profile(&app, &owner, &body).await;
    assert_eq!(status, 200, "{shown}");
    assert_eq!(shown["legal_name"], "ñ".repeat(200));
    for (field, length) in [
        ("legal_name", 201),
        ("tax_id", 201),
        ("phone", 201),
        ("email", 201),
        ("website", 201),
        ("address", 501),
    ] {
        let mut body = full_profile();
        body[field] = json!("x".repeat(length));
        assert_error(
            &app,
            put_profile(&app, &owner, &body).await,
            422,
            "validation_error",
        );
    }
    let mut body = full_profile();
    body["phone"] = json!("55\n1234");
    assert_error(
        &app,
        put_profile(&app, &owner, &body).await,
        422,
        "validation_error",
    );
    let mut body = full_profile();
    body["slogan"] = json!("x");
    assert_error(
        &app,
        put_profile(&app, &owner, &body).await,
        422,
        "validation_error",
    );
}

#[tokio::test]
async fn png_logo_round_trip() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let viewer = app.viewer_token().await;
        let (status, _, _) = get_logo(&app, &viewer).await;
        assert_eq!(status, 404, "{}", app.engine);
        let bytes = png(2, 2);
        let (status, body) = put_logo(&app, &owner, "image/png", bytes.clone()).await;
        assert_eq!(status, 204, "{}: {body}", app.engine);
        let (status, headers, served) = get_logo(&app, &viewer).await;
        assert_eq!(status, 200, "{}", app.engine);
        assert_eq!(headers["content-type"], "image/png", "{}", app.engine);
        assert_eq!(served, bytes, "{}", app.engine);
        let (_, shown) = get(&app, "/business-profile", &viewer).await;
        assert_eq!(shown["has_logo"], true, "{}", app.engine);

        let photo = jpeg(3, 2);
        let (status, body) = put_logo(&app, &owner, "image/jpeg", photo.clone()).await;
        assert_eq!(status, 204, "{}: {body}", app.engine);
        let (_, headers, served) = get_logo(&app, &viewer).await;
        assert_eq!(headers["content-type"], "image/jpeg", "{}", app.engine);
        assert_eq!(served, photo, "{}", app.engine);

        assert_eq!(delete_logo(&app, &owner).await, 204, "{}", app.engine);
        let (status, _, _) = get_logo(&app, &viewer).await;
        assert_eq!(status, 404, "{}", app.engine);
        let (_, shown) = get(&app, "/business-profile", &viewer).await;
        assert_eq!(shown["has_logo"], false, "{}", app.engine);
        assert_eq!(delete_logo(&app, &owner).await, 204, "{}", app.engine);
    }
}

#[tokio::test]
async fn png_bytes_with_svg_type_422() {
    let app = spawn_app().await;
    let owner = app.owner_token().await;
    let cases = [
        ("image/svg+xml", png(2, 2)),
        ("image/jpeg", png(2, 2)),
        ("image/png", jpeg(2, 2)),
        (
            "image/png",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec(),
        ),
        ("image/gif", b"GIF89a".to_vec()),
        ("text/plain", png(2, 2)),
        ("image/png", Vec::new()),
    ];
    for (content_type, bytes) in cases {
        let response = put_logo(&app, &owner, content_type, bytes).await;
        assert_error(&app, response, 422, "validation_error");
    }
    let (status, _, _) = get_logo(&app, &owner).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn content_type_parameters_and_case_are_accepted() {
    let app = spawn_app().await;
    let owner = app.owner_token().await;
    let (status, body) = put_logo(&app, &owner, "Image/PNG; charset=binary", png(1, 1)).await;
    assert_eq!(status, 204, "{body}");
    let (_, headers, _) = get_logo(&app, &owner).await;
    assert_eq!(headers["content-type"], "image/png");
}

#[tokio::test]
async fn svg_script_and_handlers_removed() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="40" onload="alert(1)">
<script>alert(2)</script>
<rect x="1" y="1" width="50" height="20" fill="#1565C0" onclick="alert(3)" onmouseover="alert(4)"/>
<foreignObject width="10" height="10"><div xmlns="http://www.w3.org/1999/xhtml" onclick="alert(5)">x</div></foreignObject>
<a href="javascript:alert(6)"><rect x="60" y="1" width="10" height="10"/></a>
</svg>"##;
        let stored = stored_svg(&app, &owner, svg).await;
        let lowered = stored.to_lowercase();
        for banned in [
            "script",
            "onload",
            "onclick",
            "onmouseover",
            "alert",
            "foreignobject",
            "javascript",
        ] {
            assert!(
                !lowered.contains(banned),
                "{} {banned}: {stored}",
                app.engine
            );
        }
        assert!(stored.contains("<path"), "{}: {stored}", app.engine);
    }
}

#[tokio::test]
async fn svg_external_href_not_loaded() {
    let app = spawn_app().await;
    let owner = app.owner_token().await;
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100">
<image href="file:///etc/passwd" width="10" height="10"/>
<image xlink:href="file:///C:/Windows/win.ini" width="10" height="10"/>
<image href="http://example.com/logo.png" width="10" height="10"/>
<image href="Cargo.toml" width="10" height="10"/>
<image href="data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciLz4=" width="10" height="10"/>
<image href="data:image/gif;base64,R0lGODlhAQABAAAAACw=" width="10" height="10"/>
<use href="http://example.com/sprite.svg#icon"/>
<rect width="10" height="10" fill="url(http://example.com/p.svg#g)"/>
<circle cx="50" cy="50" r="10"/>
</svg>"##;
    let stored = stored_svg(&app, &owner, svg).await;
    for banned in [
        "file:",
        "http://example.com",
        "passwd",
        "win.ini",
        "Cargo.toml",
        "image/svg+xml",
        "image/gif",
        "<image",
    ] {
        assert!(!stored.contains(banned), "{banned}: {stored}");
    }
    assert!(stored.contains("<path"), "{stored}");
}

#[tokio::test]
async fn svg_embedded_png_is_kept_and_checked() {
    let app = spawn_app().await;
    let owner = app.owner_token().await;
    let small = STANDARD.encode(png(2, 2));
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image href="data:image/png;base64,{small}" width="10" height="10"/></svg>"#
    );
    let stored = stored_svg(&app, &owner, &svg).await;
    assert!(stored.contains("data:image/png;base64,"), "{stored}");

    let huge = STANDARD.encode(png_header(10_000, 10_000));
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image href="data:image/png;base64,{huge}" width="10" height="10"/></svg>"#
    );
    let response = put_logo(&app, &owner, "image/svg+xml", svg.into_bytes()).await;
    assert_error(&app, response, 422, "validation_error");

    let lying = STANDARD.encode(jpeg(2, 2));
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image href="data:image/png;base64,{lying}" width="10" height="10"/></svg>"#
    );
    let response = put_logo(&app, &owner, "image/svg+xml", svg.into_bytes()).await;
    assert_error(&app, response, 422, "validation_error");
}

#[tokio::test]
async fn svg_css_import_not_loaded() {
    let app = spawn_app().await;
    let owner = app.owner_token().await;
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
<style>@import url("http://example.com/evil.css"); @import "file:///etc/passwd"; rect { fill: #1565C0; }</style>
<rect width="10" height="10" style="background: url(http://example.com/x.png)"/>
</svg>"#;
    let stored = stored_svg(&app, &owner, svg).await;
    for banned in ["import", "example.com", "file:", "passwd", "<style"] {
        assert!(!stored.contains(banned), "{banned}: {stored}");
    }
    assert!(
        stored.contains("#1565C0") || stored.contains("#1565c0"),
        "{stored}"
    );
}

#[tokio::test]
async fn svg_entity_expansion_refused() {
    let app = spawn_app().await;
    let owner = app.owner_token().await;
    let mut svg = String::from("<?xml version=\"1.0\"?>\n<!DOCTYPE svg [\n<!ENTITY a0 \"lol\">\n");
    for level in 1..=10 {
        let previous = format!("&a{};", level - 1).repeat(10);
        svg.push_str(&format!("<!ENTITY a{level} \"{previous}\">\n"));
    }
    svg.push_str(
        "]>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><text>&a10;</text></svg>",
    );
    let response = put_logo(&app, &owner, "image/svg+xml", svg.into_bytes()).await;
    assert_error(&app, response, 422, "validation_error");

    let external = r#"<?xml version="1.0"?>
<!DOCTYPE svg [<!ENTITY secret SYSTEM "file:///etc/passwd">]>
<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><text>&secret;</text><rect width="5" height="5"/></svg>"#;
    let (status, body) =
        put_logo(&app, &owner, "image/svg+xml", external.as_bytes().to_vec()).await;
    assert!(matches!(status, 204 | 422), "{status}: {body}");
    if status == 204 {
        let (_, _, stored) = get_logo(&app, &owner).await;
        let stored = String::from_utf8(stored).unwrap();
        assert!(!stored.contains("root:"), "{stored}");
        assert!(!stored.contains("file:"), "{stored}");
    }
}

#[tokio::test]
async fn svg_bad_or_oversized_422() {
    let app = spawn_app().await;
    let owner = app.owner_token().await;
    let gzip_magic = [0x1F, 0x8B, 0x08, 0x00].to_vec();
    let cases: Vec<Vec<u8>> = vec![
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"".to_vec(),
        b"not svg at all".to_vec(),
        b"<html><body/></html>".to_vec(),
        vec![0xFF, 0xFE, 0x00],
        gzip_magic,
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4097\" height=\"10\"/>".to_vec(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"5000\"/>".to_vec(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100000 10\"/>".to_vec(),
    ];
    for bytes in cases {
        let shown = String::from_utf8_lossy(&bytes).into_owned();
        let (status, body) = put_logo(&app, &owner, "image/svg+xml", bytes).await;
        assert_eq!(status, 422, "{shown}: {body}");
        assert_eq!(body["code"], "validation_error", "{shown}: {body}");
    }
    let stored = stored_svg(
        &app,
        &owner,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4096\" height=\"4096\"><rect width=\"1\" height=\"1\"/></svg>",
    )
    .await;
    assert!(stored.contains("<path"), "{stored}");
}

#[tokio::test]
async fn oversize_logo_413() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let mut bytes = png(2, 2);
        bytes.resize(MIB + 1, 0);
        let response = put_logo(&app, &owner, "image/png", bytes).await;
        assert_error(&app, response, 413, "payload_too_large");
        let response = put_logo(&app, &owner, "image/png", vec![0; MIB]).await;
        assert_error(&app, response, 422, "validation_error");
        let (status, _, _) = get_logo(&app, &owner).await;
        assert_eq!(status, 404, "{}", app.engine);
    }
}

#[tokio::test]
async fn huge_dimensions_422() {
    let app = spawn_app().await;
    let owner = app.owner_token().await;
    for (width, height) in [(10_000, 10_000), (4097, 1), (1, 4097)] {
        let response = put_logo(&app, &owner, "image/png", png_header(width, height)).await;
        assert_error(&app, response, 422, "validation_error");
    }
    let (status, body) = put_logo(&app, &owner, "image/png", png(4096, 1)).await;
    assert_eq!(status, 204, "{body}");
}

#[tokio::test]
async fn viewer_cannot_upload_403() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let (status, body) = put_logo(&app, &owner, "image/png", png(2, 2)).await;
        assert_eq!(status, 204, "{}: {body}", app.engine);
        for token in [app.viewer_token().await, app.bookkeeper_token().await] {
            let response = put_logo(&app, &token, "image/png", png(3, 3)).await;
            assert_error(&app, response, 403, "forbidden");
            assert_eq!(delete_logo(&app, &token).await, 403, "{}", app.engine);
            let response = put_profile(&app, &token, &full_profile()).await;
            assert_error(&app, response, 403, "forbidden");
        }
        let (_, _, served) = get_logo(&app, &owner).await;
        assert_eq!(served, png(2, 2), "{}", app.engine);
        let (status, _) = get(&app, "/business-profile", "not-a-token").await;
        assert_eq!(status, 401, "{}", app.engine);
    }
}

#[tokio::test]
async fn logo_served_with_nosniff_and_csp() {
    let app = spawn_app().await;
    let owner = app.owner_token().await;
    let viewer = app.viewer_token().await;
    for (content_type, bytes) in [
        ("image/png", png(2, 2)),
        (
            "image/svg+xml",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><rect width=\"4\" height=\"4\"/></svg>".to_vec(),
        ),
    ] {
        let (status, body) = put_logo(&app, &owner, content_type, bytes).await;
        assert_eq!(status, 204, "{body}");
        let (status, headers, _) = get_logo(&app, &viewer).await;
        assert_eq!(status, 200);
        assert_eq!(headers["content-type"], content_type);
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert_eq!(
            headers["content-security-policy"],
            "default-src 'none'; style-src 'unsafe-inline'"
        );
    }
}

#[tokio::test]
async fn svg_use_bomb_422() {
    let app = spawn_app().await;
    let owner = app.owner_token().await;
    let mut svg = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><defs><rect id=\"l0\" width=\"1\" height=\"1\"/>",
    );
    for level in 1..=7 {
        svg.push_str(&format!("<g id=\"l{level}\">"));
        for _ in 0..10 {
            svg.push_str(&format!("<use href=\"#l{}\"/>", level - 1));
        }
        svg.push_str("</g>");
    }
    svg.push_str("</defs><use href=\"#l7\"/></svg>");
    let response = put_logo(&app, &owner, "image/svg+xml", svg.into_bytes()).await;
    assert_error(&app, response, 422, "validation_error");
}

#[tokio::test]
async fn svg_wide_entity_expansion_refused() {
    let app = spawn_app().await;
    let owner = app.owner_token().await;
    let mut svg = format!(
        "<!DOCTYPE svg [<!ENTITY a \"{}\"><!ENTITY b \"{}\">]>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><desc>",
        "x".repeat(4000),
        "&a;".repeat(255)
    );
    svg.push_str(&"&b;".repeat(1000));
    svg.push_str("</desc></svg>");
    let response = put_logo(&app, &owner, "image/svg+xml", svg.into_bytes()).await;
    assert_error(&app, response, 422, "validation_error");

    let plain_doctype = r#"<?xml version="1.0"?>
<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">
<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="5" height="5"/></svg>"#;
    let stored = stored_svg(&app, &owner, plain_doctype).await;
    assert!(!stored.contains("DOCTYPE"), "{stored}");
    assert!(stored.contains("<path"), "{stored}");
}

#[tokio::test]
async fn the_openapi_document_describes_the_business_profile_routes() {
    let app = spawn_app().await;
    let document: Value = app
        .client
        .get(app.url("/api/v1/openapi.json"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let paths = &document["paths"];
    for (path, methods) in [
        ("/api/v1/business-profile", vec!["get", "put"]),
        (
            "/api/v1/business-profile/logo",
            vec!["get", "put", "delete"],
        ),
    ] {
        for method in methods {
            let operation = &paths[path][method];
            assert!(operation.is_object(), "{method} {path}");
            assert_eq!(
                operation["security"],
                json!([{ "bearer": [] }]),
                "{method} {path}"
            );
        }
    }
    let upload = &paths["/api/v1/business-profile/logo"]["put"];
    for content_type in ["image/png", "image/jpeg", "image/svg+xml"] {
        assert!(
            upload["requestBody"]["content"][content_type].is_object(),
            "{content_type}: {upload}"
        );
    }
    for status in ["204", "403", "413", "422"] {
        assert!(
            upload["responses"][status].is_object(),
            "{status}: {upload}"
        );
    }
}
