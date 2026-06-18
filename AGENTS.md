# Repository Guidelines

## Project Structure

```
├── Cargo.toml              # Package manifest and dependencies
├── config.toml.example     # Example configuration file
├── src/
│   ├── main.rs             # Application entrypoint, Axum router, server setup
│   ├── config.rs           # TOML config deserialization (server, upstream, models)
│   ├── auth.rs             # Bearer token authentication middleware
│   ├── handler.rs          # /v1/responses request handler
│   ├── upstream.rs         # Upstream HTTP client (round-robin key rotation)
│   └── translate/          # Request/response protocol conversion
│       ├── request.rs      # /v1/responses → /v1/chat/completions
│       ├── response.rs     # Chat completions → Responses API format
│       └── stream.rs       # SSE stream transformation
├── .github/workflows/      # CI/CD (multi-platform release builder)
└── test-config.toml        # Test/development configuration
```

Source lives under `src/`. Tests are colocated as `#[cfg(test)] mod tests` blocks in the files they test. No separate `tests/` directory is used.

## Build, Test, and Development Commands

| Command | Description |
|---------|-------------|
| `cargo build --release` | Production build with LTO, single codegen-unit, abort-on-panic |
| `cargo test` | Run all unit tests |
| `cargo clippy` | Lint the codebase |
| `cargo fmt` | Format source code |
| `cargo run -- config.toml` | Run locally against a config file |
| `cross build --release --target aarch64-unknown-linux-musl` | Cross-compile for Linux musl (aarch64) |

The binary is named `chatpletions2resp`. It accepts a single argument: the path to a TOML config file (defaults to `config.toml`).

## Coding Style & Naming Conventions

- **Indentation**: 4 spaces. No tabs.
- **Naming**: `snake_case` for functions, variables, and modules; `PascalCase` for types and enums; `SCREAMING_SNAKE_CASE` for constants.
- **Error handling**: `anyhow::Result` at the application boundary; domain types use plain `Result<T, E>` with custom error enums where appropriate.
- **Imports group order**: standard library → external crates → `crate::` modules, separated by blank lines.
- **Formatting**: Default `rustfmt` settings. No `rustfmt.toml` override — run `cargo fmt` before committing.
- **Linting**: Target `clippy::all` and `clippy::pedantic` — no special allowances configured. Run `cargo clippy` and address warnings.

## Testing Guidelines

- **Framework**: Rust's built-in `#[test]` infrastructure.
- **Location**: Tests are `#[cfg(test)] mod tests { ... }` blocks at the bottom of each source file (not in a separate `tests/` directory).
- **Naming**: Test functions use `snake_case` with descriptive names (e.g., `test_maps_input_text_to_user_message`).
- **Coverage**: Focus on protocol conversion logic in `translate/` — every mapping between `responses` and `chat/completions` formats should have a unit test.
- **No integration tests**: The proxy is tested via manual `curl` commands against a running instance. Add integration tests if the test surface expands.
- **Run**: `cargo test` (no special harness or flags needed).

## Commit & Pull Request Guidelines

This project uses **Conventional Commits** (as seen in Git history):

- `feat:` — New feature (e.g., `feat: initial release - chat/completions to responses proxy`)
- `fix:` — Bug fix (e.g., `fix: switch reqwest from native-tls to rustls-tls for cross-compilation`)
- `chore:` — Maintenance, tooling, version bumps (e.g., `chore: set version to 0.0.1`)

PR descriptions should explain what the change does, why it's needed, and any configuration implications. Link related issues where applicable.

## Release Process

Releases are triggered manually via the `Release` GitHub Actions workflow (`workflow_dispatch`). The workflow:

1. Builds binaries for 8 targets (Linux glibc/musl x86_64 + aarch64, Windows x86_64, macOS x86_64 + aarch64)
2. Signs archives with SHA256 checksums
3. Creates a Git tag (`v<version>`) and a GitHub release with attached artifacts

To trigger a release, go to **Actions → Release → Run workflow** and provide a version number (e.g., `0.2.0`).

## Configuration

The proxy is configured via a TOML file with three sections:

- `[server]` — Bind address and client API keys for authentication. Optionally accepts `debug = true` to enable verbose upstream request/response logging (default: `false`).
- `[upstream]` — Upstream base URL and API keys (keys are rotated in round-robin order).
- `[models]` — Map client-visible model names to upstream model names.

See `config.toml.example` for a complete reference.

When `debug` is enabled in `[server]`, the proxy logs full upstream request bodies and raw SSE frames via the `upstream_raw` log target at `info` level. This is useful for debugging protocol conversion issues but is suppressed by default to reduce log noise.
