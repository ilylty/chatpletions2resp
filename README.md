# chatpletions2resp

[![Release](https://github.com/ilylty/chatpletions2resp/actions/workflows/release.yml/badge.svg)](https://github.com/ilylty/chatpletions2resp/actions/workflows/release.yml)
[![License](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A lightweight Rust proxy that converts OpenAI-compatible `/v1/chat/completions` API endpoints into the newer `/v1/responses` format. Ideal for tools that expect the Responses API but only have access to traditional Chat Completions providers.

## Features

- **Protocol conversion**: Transparently maps `/v1/responses` requests to `/v1/chat/completions` format
- **Streaming support**: Full SSE streaming with event mapping (`response.output_text.delta`, `response.completed`, etc.)
- **Cross-platform**: Windows, Linux (glibc + musl static), macOS (Intel + Apple Silicon)
- **Multi-key load balancing**: Round-robin distribution across multiple upstream API keys
- **Model alias mapping**: Map client-visible model names to upstream model names
- **Bearer token authentication**: Protect your proxy with API keys

## Quick Start

### 1. Create a config file

```toml
[server]
listen = "0.0.0.0:8317"
api_keys = ["sk-proxy-admin-123"]

[upstream]
base_url = "https://api.deepseek.com"
api_keys = ["sk-your-deepseek-key"]

[models]
"gpt-4o" = "deepseek-chat"
"deepseek-r1" = "deepseek-reasoner"
```

### 2. Run

```bash
chatpletions2resp config.toml
```

### 3. Test

```bash
curl http://localhost:8317/v1/responses \
  -H "Authorization: Bearer sk-proxy-admin-123" \
  -H "Content-Type: application/json" \
  -d '{
    "model": "gpt-4o",
    "input": [{"role": "user", "content": [{"type": "input_text", "text": "Hello!"}]}],
    "stream": false
  }'
```

## Configuration Reference

### `[server]`

| Field | Type | Description |
|-------|------|-------------|
| `listen` | string | Bind address (`0.0.0.0:8317`) |
| `api_keys` | string[] | Client authentication keys |

### `[upstream]`

| Field | Type | Description |
|-------|------|-------------|
| `base_url` | string | Upstream API base URL |
| `api_keys` | string[] | Upstream API keys (round-robin) |

### `[models]`

Key-value pairs mapping client model names to upstream model names.

```toml
[models]
"gpt-4o" = "deepseek-chat"
"claude-3-opus" = "claude-3-opus-20240229"
```

## Build from Source

```bash
cargo build --release
```

### Cross-compile (Linux musl static)

```bash
cargo install cross
cross build --release --target x86_64-unknown-linux-musl
```

## Request Conversion

The proxy converts between these two formats:

| `/v1/responses` | `/v1/chat/completions` |
|-----------------|------------------------|
| `instructions` | `messages[0]` (role: system) |
| `input[]` | `messages[]` |
| `max_output_tokens` | `max_tokens` |
| `tools[].type: "function"` | `tools[].type: "function"` |
| `reasoning.effort` | `reasoning_effort` |
| `input[].type: "function_call"` | `assistant` message with `tool_calls` |
| `input[].type: "function_call_output"` | `tool` message |

## License

MIT
