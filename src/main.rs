mod auth;
mod config;
mod handler;
mod translate;
mod upstream;

use std::net::SocketAddr;
use std::sync::Arc;

use axum::routing::post;
use axum::Router;
use tokio::net::TcpListener;
use tower_http::cors::{Any, CorsLayer};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "config.toml".to_string());
    let config = Arc::new(config::Config::load(&config_path)?);

    // Build log filter: suppress upstream_raw debug logs unless config.debug is true
    let filter = if config.server.debug {
        EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| EnvFilter::new("info"))
    } else {
        EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| EnvFilter::new("info"))
            .add_directive("upstream_raw=off".parse().unwrap())
    };

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .init();

    let listen_addr: SocketAddr = config.server.listen.parse()?;

    let api_keys = Arc::new(config.server.api_keys.clone());
    let upstream_client = upstream::UpstreamClient::new(config.clone());

    let app_state = Arc::new(handler::AppState {
        config,
        upstream_client,
        api_keys: api_keys.clone(),
    });

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let app = Router::new()
        .route("/v1/responses", post(handler::responses_handler))
        .layer(axum::middleware::from_fn_with_state(
            app_state.clone(),
            auth::auth_middleware,
        ))
        .layer(cors)
        .with_state(app_state);

    let listener = TcpListener::bind(listen_addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}
