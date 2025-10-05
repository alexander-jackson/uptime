use std::ops::DerefMut;

use chrono::Duration;
use color_eyre::eyre::Result;
use serde::Serialize;
use sqlx::types::chrono::{DateTime, Utc};
use sqlx::{PgPool, Postgres};
use sqlx_bootstrap::{ApplicationConfig, BootstrapConfig, ConnectionConfig, RootConfig};
use uuid::Uuid;

use crate::poller::FailureReason;
use crate::utils::get_env_var;

type Transaction = sqlx::Transaction<'static, Postgres>;

pub async fn bootstrap() -> Result<PgPool> {
    let root_username = get_env_var("ROOT_USERNAME")?;
    let root_password = get_env_var("ROOT_PASSWORD")?;
    let root_database = get_env_var("ROOT_DATABASE")?;

    let app_username = get_env_var("APP_USERNAME")?;
    let app_password = get_env_var("APP_PASSWORD")?;
    let app_database = get_env_var("APP_DATABASE")?;

    let host = get_env_var("DATABASE_HOST")?;
    let port = get_env_var("DATABASE_PORT")?.parse()?;

    let root_config = RootConfig::new(&root_username, &root_password, &root_database);
    let app_config = ApplicationConfig::new(&app_username, &app_password, &app_database);
    let conn_config = ConnectionConfig::new(&host, port);

    let config = BootstrapConfig::new(root_config, app_config, conn_config);
    let pool = config.bootstrap().await?;

    sqlx::migrate!().run(&pool).await?;

    Ok(pool)
}

#[derive(Serialize)]
pub struct Origin {
    pub origin_uid: Uuid,
    pub uri: String,
}

#[derive(Debug, Serialize)]
pub struct OriginWithLatestStatus {
    pub uri: String,
    pub queried_at: DateTime<Utc>,
    pub status: OriginStatus,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum OriginStatus {
    Success {
        status_code: u16,
        latency_millis: u64,
    },
    Failure {
        reason: String,
    },
}

#[derive(Debug)]
struct OriginLatestStatusRow {
    uri: Option<String>,
    status_type: Option<String>,
    status_code: Option<String>,
    latency_millis: Option<String>,
    failure_reason: Option<String>,
    queried_at: Option<DateTime<Utc>>,
}

pub async fn insert_origin(pool: &PgPool, origin_uid: Uuid, uri: &str) -> Result<()> {
    sqlx::query!(
        r#"
            INSERT INTO origin (origin_uid, uri)
            VALUES ($1, $2)
        "#,
        origin_uid,
        uri,
    )
    .execute(pool)
    .await?;

    Ok(())
}

pub async fn fetch_origins(pool: &PgPool) -> Result<Vec<Origin>> {
    let origins = sqlx::query_as!(
        Origin,
        r#"
            SELECT origin_uid, uri
            FROM origin
        "#
    )
    .fetch_all(pool)
    .await?;

    Ok(origins)
}

pub async fn fetch_origins_with_latest_status(
    pool: &PgPool,
) -> Result<Vec<OriginWithLatestStatus>> {
    let rows = sqlx::query_as!(
        OriginLatestStatusRow,
        r#"
            WITH latest_success AS (
                SELECT DISTINCT ON (o.id)
                    o.id as origin_id,
                    o.uri,
                    'success' as status_type,
                    q.queried_at,
                    q.status::text as status_code,
                    q.latency_millis::text as latency_millis,
                    NULL as failure_reason
                FROM origin o
                JOIN query q ON o.id = q.origin_id
                ORDER BY o.id, q.queried_at DESC
            ),
            latest_failure AS (
                SELECT DISTINCT ON (o.id)
                    o.id as origin_id,
                    o.uri,
                    'failure' as status_type,
                    qf.queried_at,
                    NULL as status_code,
                    NULL as latency_millis,
                    qfr.name as failure_reason
                FROM origin o
                JOIN query_failure qf ON o.id = qf.origin_id
                JOIN query_failure_reason qfr ON qfr.id = qf.failure_reason_id
                ORDER BY o.id, qf.queried_at DESC
            ),
            combined AS (
                SELECT * FROM latest_success
                UNION ALL
                SELECT * FROM latest_failure
            ),
            final_latest AS (
                SELECT DISTINCT ON (origin_id)
                    uri,
                    status_type,
                    status_code,
                    latency_millis,
                    failure_reason,
                    queried_at
                FROM combined
                ORDER BY origin_id, queried_at DESC
            )
            SELECT 
                uri,
                status_type,
                status_code,
                latency_millis,
                failure_reason,
                queried_at
            FROM final_latest
            ORDER BY uri
        "#
    )
    .fetch_all(pool)
    .await?;

    let origins = rows
        .into_iter()
        .map(|row| {
            let status = match row.status_type.as_ref().unwrap().as_str() {
                "success" => OriginStatus::Success {
                    status_code: row.status_code.unwrap().parse().unwrap(),
                    latency_millis: row.latency_millis.unwrap().parse().unwrap(),
                },
                "failure" => OriginStatus::Failure {
                    reason: row.failure_reason.unwrap(),
                },
                _ => unreachable!("Invalid status type from database"),
            };

            OriginWithLatestStatus {
                uri: row.uri.unwrap(),
                queried_at: row.queried_at.unwrap(),
                status,
            }
        })
        .collect();

    Ok(origins)
}

pub async fn insert_query(
    tx: &mut Transaction,
    origin_uid: Uuid,
    status: u16,
    latency_millis: i64,
    queried_at: DateTime<Utc>,
) -> Result<Uuid> {
    let query_uid = Uuid::new_v4();

    sqlx::query!(
        r#"
            INSERT INTO query (query_uid, origin_id, status, latency_millis, queried_at)
            VALUES (
                $1,
                (SELECT id FROM origin WHERE origin_uid = $2),
                $3,
                $4,
                $5
            )
        "#,
        query_uid,
        origin_uid,
        status as i16,
        latency_millis,
        queried_at
    )
    .execute(tx.deref_mut())
    .await?;

    Ok(query_uid)
}

pub async fn insert_query_failure(
    tx: &mut Transaction,
    origin_uid: Uuid,
    failure_reason: FailureReason,
    queried_at: DateTime<Utc>,
) -> Result<Uuid> {
    let query_failure_uid = Uuid::new_v4();

    sqlx::query!(
        r#"
            INSERT INTO query_failure (query_failure_uid, origin_id, failure_reason_id, queried_at)
            VALUES (
                $1,
                (SELECT id FROM origin WHERE origin_uid = $2),
                (SELECT id FROM query_failure_reason WHERE name = $3),
                $4
            )
        "#,
        query_failure_uid,
        origin_uid,
        failure_reason.as_str(),
        queried_at
    )
    .execute(tx.deref_mut())
    .await?;

    Ok(query_failure_uid)
}

pub async fn failure_rate_exceeded(
    pool: &PgPool,
    origin_uid: Uuid,
    limit: u16,
    period: Duration,
) -> Result<bool> {
    let end = Utc::now();
    let start = end - period;

    let exceeded = sqlx::query_scalar!(
        r#"
            SELECT COUNT(*) >= $2
            FROM query_failure qf
            JOIN origin o ON o.id = qf.origin_id
            WHERE o.origin_uid = $1
            AND qf.queried_at BETWEEN $3 AND $4
        "#,
        origin_uid,
        limit as i32,
        start,
        end,
    )
    .fetch_one(pool)
    .await?
    .expect("Count returned a null value");

    Ok(exceeded)
}

pub async fn insert_notification(
    pool: &PgPool,
    origin_uid: Uuid,
    topic: &str,
    subject: &str,
    message: &str,
    created_at: DateTime<Utc>,
) -> Result<Uuid> {
    let notification_uid = Uuid::new_v4();

    sqlx::query!(
        r#"
            INSERT INTO notification (notification_uid, origin_id, topic, subject, message, created_at)
            VALUES (
                $1,
                (SELECT id FROM origin WHERE origin_uid = $2),
                $3,
                $4,
                $5,
                $6
            )
        "#,
        notification_uid,
        origin_uid,
        topic,
        subject,
        message,
        created_at
    )
    .execute(pool)
    .await?;

    Ok(notification_uid)
}

pub async fn latest_notification_older_than(
    pool: &PgPool,
    origin_uid: Uuid,
    cooldown: Duration,
) -> Result<bool> {
    let boundary = Utc::now() - cooldown;

    let notification = sqlx::query_scalar!(
        r#"
            SELECT NOT EXISTS (
                SELECT
                FROM notification n
                JOIN origin o ON o.id = n.origin_id
                WHERE o.origin_uid = $1
                AND n.created_at > $2
                LIMIT 1
            )
        "#,
        origin_uid,
        boundary,
    )
    .fetch_one(pool)
    .await?
    .expect("Exists returned a null value");

    Ok(notification)
}
