# GitHub Copilot Instructions

## Project Overview
This is an uptime monitoring service that checks website availability and sends SNS alerts. It combines a continuous poller with a web dashboard. The service is designed to run as an AWS Lambda or containerized service.

## Architecture & Key Components

### Dual Runtime Model
- **Poller**: Background task that queries all origins every 60 seconds (`poller::Poller::run()`)
- **Web Server**: Axum HTTP server serving dashboard and management endpoints (`router.rs`)
- Both run concurrently via `tokio::join!()` in `main.rs`

### Database Schema Pattern
- Uses PostgreSQL with `sqlx` migrations in `migrations/`
- Primary entities: `origin` (monitored URLs), `query` (success metrics), `query_failure` (failure tracking), `notification` (alert history)
- All tables use both auto-increment IDs and UUID fields for external references
- Alert logic tracks failures within time windows using `query_failure.queried_at` indexes

### Alert System Architecture
```rust
// AlertThreshold controls notification behavior
AlertThreshold {
    failure_limit: 3,           // failures needed to trigger alert
    window_period: 5 minutes,   // time window for failure counting
    cooldown: 1 hour           // minimum time between notifications
}
```

## Development Patterns

### Environment Configuration
All config via environment variables using `utils::get_env_var()`:
- Database: `ROOT_USERNAME`, `APP_USERNAME`, `DATABASE_HOST`, etc.
- AWS: `SNS_TOPIC` for alert routing
- Server: `SERVER_ADDR` for binding

### Database Bootstrap Pattern
Uses `sqlx-bootstrap` crate for dual-user setup (root + app user) - see `persistence::bootstrap()`

### Error Handling
- `color-eyre` for error context throughout
- Custom `FailureReason` enum maps `reqwest::Error` to database-stored failure types
- All async functions return `Result<T>` with contextual error wrapping

### Testing Strategy
- Mock implementations for external services (see `MockSnsClient` in `poller/tests.rs`)
- Integration tests use real database connections
- `mockito` for HTTP mocking in dev dependencies

## File Organization

### Core Modules
- `main.rs`: Application bootstrap and concurrent runtime setup
- `poller/mod.rs`: Core polling logic and alert threshold management
- `persistence.rs`: All database operations and query builders
- `router.rs`: Web dashboard with Axum routes and form handling
- `templates.rs`: Tera template engine wrapper for HTML rendering

### Template System
- Uses Tera templates in `templates/*.tera.html`
- `TemplateEngine::render_serialized()` for type-safe context passing
- Returns `RenderedTemplate` that implements `IntoResponse`

## Build & Deployment

### Docker Multi-stage Build
- Uses `cargo-chef` for dependency caching
- Targets `x86_64-unknown-linux-musl` for minimal containers
- Requires `SQLX_OFFLINE=true` for builds without database connection
- Templates and migrations copied into container

### Database Migrations
- `sqlx migrate!()` macro runs migrations on startup
- `build.rs` triggers rebuilds when migrations change
- Use `.sqlx/` directory for offline query verification

## Key Conventions

### UUID Usage
Every entity has both auto-increment `id` and `uuid` field - use UUIDs for external APIs, IDs for internal foreign keys.

### Async Patterns
Prefer `tokio::join!()` for concurrent operations, `tokio::time::sleep()` for polling intervals.

### Configuration Pattern
Always use `get_env_var()` wrapper instead of direct `std::env::var()` for consistent error handling.