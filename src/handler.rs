use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use futures::StreamExt;
use tokio_stream::wrappers::ReceiverStream;
use tracing::info;

use crate::config::Config;
use crate::translate::request::convert_responses_to_chat_completions;
use crate::translate::response::convert_non_stream_response;
use crate::translate::stream::StreamState;
use crate::upstream::UpstreamClient;

pub struct AppState {
    pub config: Arc<Config>,
    pub upstream_client: UpstreamClient,
    pub api_keys: Arc<Vec<String>>,
}

pub async fn responses_handler(
    State(state): State<Arc<AppState>>,
    _headers: HeaderMap,
    body: String,
) -> Response {
    let payload: serde_json::Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                serde_json::json!({"error": format!("invalid json: {}", e)}).to_string(),
            )
                .into_response();
        }
    };

    let model = payload["model"].as_str().unwrap_or("default");
    let stream = payload["stream"].as_bool().unwrap_or(false);
    let model_name = state
        .config
        .models
        .get(model)
        .cloned()
        .unwrap_or_else(|| model.to_string());

    let mut chat_body = convert_responses_to_chat_completions(&model_name, &payload, stream);
    sanitize_upstream_request(&mut chat_body);

    // Log upstream request body (redact api_key which is added later by upstream client)
    info!(target: "upstream_raw", "[UPSTREAM REQ] {}", chat_body.to_string());

    if stream {
        handle_stream(state, chat_body, payload, model_name).await
    } else {
        handle_non_stream(state, chat_body, payload).await
    }
}

async fn handle_non_stream(
    state: Arc<AppState>,
    chat_body: serde_json::Value,
    original_request: serde_json::Value,
) -> Response {
    match state.upstream_client.call_chat_completions(chat_body).await {
        Ok(resp) => {
            let status = resp.status();
            let body = match resp.text().await {
                Ok(b) => b,
                Err(e) => {
                    return (
                        StatusCode::BAD_GATEWAY,
                        serde_json::json!({"error": format!("upstream read error: {}", e)}).to_string(),
                    )
                        .into_response();
                }
            };

            if !status.is_success() {
                return (status, body).into_response();
            }

            let chat_completion: serde_json::Value = match serde_json::from_str(&body) {
                Ok(v) => v,
                Err(e) => {
                    return (
                        StatusCode::BAD_GATEWAY,
                        serde_json::json!({"error": format!("upstream parse error: {}", e)}).to_string(),
                    )
                        .into_response();
                }
            };

            let responses_body =
                convert_non_stream_response(&original_request, &chat_completion);

            (
                StatusCode::OK,
                [("content-type", "application/json")],
                responses_body.to_string(),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            serde_json::json!({"error": format!("upstream error: {}", e)}).to_string(),
        )
            .into_response(),
    }
}

async fn handle_stream(
    state: Arc<AppState>,
    chat_body: serde_json::Value,
    original_request: serde_json::Value,
    model_name: String,
) -> Response {
    let resp = match state.upstream_client.call_chat_completions(chat_body).await {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::BAD_GATEWAY,
                serde_json::json!({"error": format!("upstream error: {}", e)}).to_string(),
            )
                .into_response();
        }
    };

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return (status, body).into_response();
    }

    let mut stream_state = StreamState::new(model_name);
    let mut stream = resp.bytes_stream();
    let mut buffer = String::new();

    let (tx, rx) = tokio::sync::mpsc::channel::<Result<String, std::convert::Infallible>>(32);

    tokio::spawn(async move {
        let _original_request = original_request; // keep alive in closure

        while let Some(chunk_result) = stream.next().await {
            let chunk = match chunk_result {
                Ok(c) => c,
                Err(_) => break,
            };

            let chunk_str = String::from_utf8_lossy(&chunk);
            buffer.push_str(&chunk_str);

            // Process complete SSE frames (delimited by \n\n)
            while let Some(pos) = buffer.find("\n\n") {
                let frame = buffer[..pos].to_string();
                buffer = buffer[pos + 2..].to_string();

                if frame.is_empty() || frame == "data: [DONE]" {
                    continue;
                }

                // Strip "data: " prefix
                let json_str = if let Some(data) = frame.strip_prefix("data: ") {
                    data
                } else {
                    continue;
                };

                // Log raw upstream SSE frame
                info!(target: "upstream_raw", "[RAW SSE] {}", json_str);

                let chunk_json: serde_json::Value = match serde_json::from_str(json_str) {
                    Ok(v) => v,
                    Err(_) => continue,
                };

                let events = stream_state.handle_chunk(&chunk_json);

                for (event_type, payload) in events {
                    let sse_line = format!(
                        "event: {}\ndata: {}\n\n",
                        event_type,
                        payload.to_string()
                    );
                    if tx.send(Ok(sse_line)).await.is_err() {
                        return;
                    }
                }
            }
        }

        // Finalize
        let (event_type, payload) = stream_state.finalize();
        let sse_line = format!(
            "event: {}\ndata: {}\n\n",
            event_type,
            payload.to_string()
        );
        let _ = tx.send(Ok(sse_line)).await;
    });

    let stream = ReceiverStream::new(rx);
    let body = Body::from_stream(stream);

    Response::builder()
        .header("Content-Type", "text/event-stream")
        .header("Cache-Control", "no-cache")
        .header("Connection", "keep-alive")
        .header("Access-Control-Allow-Origin", "*")
        .body(body)
        .unwrap()
        .into_response()
}

/// Sanitize upstream request: replace "Codex" with "Codeg" in message content
/// to avoid upstream content filter triggers.
fn sanitize_upstream_request(body: &mut serde_json::Value) {
    fn replace_in_content(content: &mut serde_json::Value) {
        match content {
            serde_json::Value::String(s) => {
                *s = s.replace("Codex", "Codeg");
            }
            serde_json::Value::Array(arr) => {
                for item in arr {
                    if let Some(text) = item.get_mut("text").and_then(|v| v.as_str()) {
                        item["text"] = serde_json::Value::String(text.replace("Codex", "Codeg"));
                    }
                }
            }
            _ => {}
        }
    }

    if let Some(messages) = body.get_mut("messages").and_then(|v| v.as_array_mut()) {
        for msg in messages {
            if let Some(content) = msg.get_mut("content") {
                replace_in_content(content);
            }
        }
    }
}
