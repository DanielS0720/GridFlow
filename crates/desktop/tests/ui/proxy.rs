use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use gridflow_client::{ApiClient, parse_server_url};
use tokio::sync::oneshot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Post {
    pub path: String,
    pub key: String,
    pub status: u16,
    pub replayed: bool,
}

type HeldGet = (String, oneshot::Receiver<()>);

#[derive(Clone, Default)]
pub struct Proxy {
    lose_next: Arc<AtomicBool>,
    hold_next: Arc<Mutex<Option<oneshot::Receiver<()>>>>,
    refuse_next: Arc<Mutex<Option<StatusCode>>>,
    posts: Arc<Mutex<Vec<Post>>>,
    gets: Arc<Mutex<Vec<String>>>,
    suggest_rates: Arc<AtomicBool>,
    hold_get: Arc<Mutex<Option<HeldGet>>>,
}

impl Proxy {
    pub async fn before(client: &ApiClient) -> (ApiClient, Proxy) {
        let proxy = Proxy::default();
        let origin = client.base_url().origin().ascii_serialization();
        let handler = proxy.clone();
        let router = Router::new().fallback(move |request: Request| {
            let (handler, origin) = (handler.clone(), origin.clone());
            async move { handler.pass(&origin, request).await }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let url = parse_server_url(&format!("http://{address}")).unwrap();
        let through = ApiClient::new(url).unwrap();
        through.set_token(client.token());
        (through, proxy)
    }

    pub fn lose_next(&self) {
        self.lose_next.store(true, Ordering::SeqCst);
    }

    pub fn answer_next(&self) {
        self.lose_next.store(false, Ordering::SeqCst);
    }

    pub fn hold_next(&self) -> oneshot::Sender<()> {
        let (release, released) = oneshot::channel();
        *self.hold_next.lock().unwrap() = Some(released);
        release
    }

    pub fn refuse_next(&self, status: u16) {
        *self.refuse_next.lock().unwrap() = Some(StatusCode::from_u16(status).unwrap());
    }

    pub fn suggest_rates(&self) {
        self.suggest_rates.store(true, Ordering::SeqCst);
    }

    pub fn hold_get(&self, part: &str) -> oneshot::Sender<()> {
        let (release, released) = oneshot::channel();
        *self.hold_get.lock().unwrap() = Some((part.to_owned(), released));
        release
    }

    pub fn holding_get(&self) -> bool {
        self.hold_get.lock().unwrap().is_none()
    }

    pub fn answered(&self) -> usize {
        self.posts.lock().unwrap().len()
    }

    pub fn take_posts(&self) -> Vec<Post> {
        std::mem::take(&mut self.posts.lock().unwrap())
    }

    pub fn take_gets(&self) -> Vec<String> {
        std::mem::take(&mut self.gets.lock().unwrap())
    }

    async fn pass(&self, origin: &str, request: Request) -> Response {
        let refused = if request.method() == Method::POST {
            self.refuse_next.lock().unwrap().take()
        } else {
            None
        };
        if let Some(status) = refused {
            let body = match status {
                StatusCode::UNPROCESSABLE_ENTITY => {
                    r#"{"code":"validation_error","message":"date: out of range."}"#
                }
                _ => r#"{"code":"too_many_requests","message":"too many requests"}"#,
            };
            return (status, body).into_response();
        }
        let (parts, body) = request.into_parts();
        if parts.method == Method::GET {
            let path = parts.uri.path().trim_start_matches("/api/v1/");
            self.gets.lock().unwrap().push(path.to_owned());
            let query = parts.uri.query().unwrap_or_default();
            if path == "exchange-rates/suggested" && self.suggest_rates.load(Ordering::SeqCst) {
                let date = query.split("date=").nth(1).unwrap().get(..10).unwrap();
                let day = &date[8..];
                let body = format!(
                    r#"{{"currency":"USD","date":"{date}","rate":"18.{day}0000","source":"stub"}}"#
                );
                return (StatusCode::OK, body).into_response();
            }
            let held = {
                let mut held = self.hold_get.lock().unwrap();
                held.take_if(|(part, _)| path.contains(part.as_str()))
            };
            if let Some((_, released)) = held {
                let _ = released.await;
            }
        }
        let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        let direct = reqwest::Client::builder().no_proxy().build().unwrap();
        let sent = direct
            .request(parts.method.clone(), format!("{origin}{}", parts.uri))
            .headers(parts.headers.clone())
            .body(body)
            .send()
            .await;
        let Ok(answer) = sent else {
            return StatusCode::BAD_GATEWAY.into_response();
        };
        let status = answer.status();
        if parts.method == Method::POST {
            let key = parts.headers.get("Idempotency-Key");
            self.posts.lock().unwrap().push(Post {
                path: parts.uri.path().trim_start_matches("/api/v1/").to_owned(),
                key: key.map_or("", |key| key.to_str().unwrap()).to_owned(),
                status: status.as_u16(),
                replayed: answer.headers().contains_key("Idempotency-Replayed"),
            });
            let held = self.hold_next.lock().unwrap().take();
            if let Some(released) = held {
                let _ = released.await;
            }
            if self.lose_next.swap(false, Ordering::SeqCst) {
                return (StatusCode::GATEWAY_TIMEOUT, "<html>timeout</html>").into_response();
            }
        }
        (status, answer.bytes().await.unwrap()).into_response()
    }
}
