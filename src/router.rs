use std::time::Duration;

use axum::extract::State;
use axum::response::Redirect;
use axum::routing::get;
use axum::{Form, Router};
use chrono::Utc;
use color_eyre::eyre::Result;
use humantime::format_duration;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tower_http::services::ServeDir;
use uuid::Uuid;

use crate::templates::{RenderedTemplate, TemplateEngine};
use crate::persistence::OriginStatus;

#[derive(Clone)]
struct ApplicationState {
    pool: PgPool,
    template_engine: TemplateEngine,
}

pub fn build(pool: PgPool) -> Result<Router> {
    let template_engine = TemplateEngine::new()?;
    let state = ApplicationState {
        pool,
        template_engine,
    };

    let router = Router::new()
        .route("/", get(index))
        .route("/add-origin", get(add_origin_template).post(add_origin))
        .nest_service("/assets", ServeDir::new("assets"))
        .with_state(state);

    Ok(router)
}

#[derive(Serialize)]
struct IndexOrigin {
    uri: String,
    status: u16,
    latency_millis: u64,
    queried: String,
}

#[derive(Serialize)]
struct OriginFailure {
    uri: String,
    failure_reason: String,
    queried: String,
}

#[derive(Serialize)]
struct IndexContext {
    origins: Vec<IndexOrigin>,
    failing_origins: Vec<OriginFailure>,
    total_origins: usize,
}

async fn index(
    State(ApplicationState {
        pool,
        template_engine,
    }): State<ApplicationState>,
) -> RenderedTemplate {
    let all_origins = crate::persistence::fetch_origins_with_latest_status(&pool)
        .await
        .expect("failed to fetch origins with latest status");

    let mut successful_origins = Vec::new();
    let mut failed_origins = Vec::new();

    for origin_with_status in all_origins {
        let delta = (Utc::now() - origin_with_status.queried_at).abs();
        let duration = Duration::from_millis(delta.num_milliseconds() as u64);
        let queried = format_duration(duration).to_string();

        match origin_with_status.status {
            OriginStatus::Success { status_code, latency_millis } => {
                successful_origins.push(IndexOrigin {
                    uri: origin_with_status.uri,
                    status: status_code,
                    latency_millis,
                    queried,
                });
            }
            OriginStatus::Failure { reason } => {
                failed_origins.push(OriginFailure {
                    uri: origin_with_status.uri,
                    failure_reason: reason,
                    queried,
                });
            }
        }
    }

    let total_origins = successful_origins.len() + failed_origins.len();

    let context = IndexContext {
        origins: successful_origins,
        failing_origins: failed_origins,
        total_origins,
    };

    template_engine
        .render_serialized("index.tera.html", &context)
        .expect("failed to render template")
}

async fn add_origin_template(
    State(ApplicationState {
        template_engine, ..
    }): State<ApplicationState>,
) -> RenderedTemplate {
    template_engine
        .render_contextless("add-origin.tera.html")
        .expect("failed to render template")
}

#[derive(Deserialize)]
struct OriginCreationRequest {
    uri: String,
}

async fn add_origin(
    State(ApplicationState { pool, .. }): State<ApplicationState>,
    Form(OriginCreationRequest { uri }): Form<OriginCreationRequest>,
) -> Redirect {
    let origin_uid = Uuid::new_v4();

    crate::persistence::insert_origin(&pool, origin_uid, &uri)
        .await
        .expect("failed to insert origin");

    Redirect::to("/")
}
