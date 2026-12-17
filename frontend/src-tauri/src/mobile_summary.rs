use crate::state::AppState;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use uuid::Uuid;

const MAX_FILE_BYTES: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Transfer {
    version: u32,
    meeting_id: Uuid,
    title: String,
    meeting_date: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    summary: Sections,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Sections {
    overview: String,
    decisions: Vec<String>,
    action_items: Vec<String>,
}

impl Transfer {
    fn parse(contents: &str) -> Result<Self, String> {
        if contents.len() > MAX_FILE_BYTES {
            return Err("Meetily summary files must be 256 KiB or smaller".into());
        }
        let mut transfer: Self = serde_json::from_str(contents).map_err(|_| {
            "This file is missing required Meetily summary fields or contains invalid JSON"
        })?;
        if transfer.version != 1 {
            return Err("This Meetily summary file version is unsupported".into());
        }
        transfer.title = transfer.title.trim().to_string();
        if transfer.meeting_id.is_nil()
            || transfer.title.is_empty()
            || transfer.title.chars().count() > 200
            || transfer.title.chars().any(char::is_control)
            || transfer.updated_at < transfer.meeting_date
            || transfer.summary.overview.trim().is_empty()
        {
            return Err("This file contains invalid meeting details or an empty summary".into());
        }
        Ok(transfer)
    }

    fn summary_result(&self) -> String {
        fn markdown_text(value: &str) -> String {
            let mut escaped = String::new();
            for character in value
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
            {
                if character.is_ascii_punctuation() {
                    escaped.push('\\');
                }
                escaped.push(character);
            }
            escaped
        }

        let mut markdown = format!("## Overview\n\n{}", markdown_text(&self.summary.overview));
        for (heading, items) in [
            ("Decisions", &self.summary.decisions),
            ("Action Items", &self.summary.action_items),
        ] {
            let items = items
                .iter()
                .map(|item| item.trim())
                .filter(|item| !item.is_empty());
            for (index, item) in items.enumerate() {
                if index == 0 {
                    markdown.push_str(&format!("\n\n## {heading}\n"));
                }
                markdown.push_str(&format!("\n- {}", markdown_text(item)));
            }
        }
        serde_json::json!({ "markdown": markdown }).to_string()
    }
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ImportOutcome {
    Imported { meeting_id: String },
    AlreadyImported { meeting_id: String },
    ConfirmReplace { confirmation: String },
}

#[tauri::command]
pub async fn import_mobile_summary(
    state: tauri::State<'_, AppState>,
    contents: String,
    confirmation: Option<String>,
) -> Result<ImportOutcome, String> {
    let transfer = Transfer::parse(&contents)?;
    import_summary(
        state.db_manager.pool(),
        transfer,
        &contents,
        confirmation.as_deref(),
    )
    .await
}

fn storage_error(error: sqlx::Error) -> String {
    log::error!("Could not persist mobile summary: {error}");
    "Could not save the imported meeting summary".into()
}

fn hash(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

async fn import_summary(
    pool: &SqlitePool,
    transfer: Transfer,
    contents: &str,
    confirmation: Option<&str>,
) -> Result<ImportOutcome, String> {
    let meeting_id = transfer.meeting_id.to_string();
    let result = transfer.summary_result();
    let now = Utc::now();
    let mut transaction = pool.begin().await.map_err(storage_error)?;

    // Acquire a SQLite write lock before inspecting prior imports or local edits.
    let inserted = sqlx::query(
        "INSERT INTO meetings (id, title, created_at, updated_at) VALUES (?, ?, ?, ?)
         ON CONFLICT(id) DO NOTHING",
    )
    .bind(&meeting_id)
    .bind(&transfer.title)
    .bind(transfer.meeting_date)
    .bind(now)
    .execute(&mut *transaction)
    .await
    .map_err(storage_error)?
    .rows_affected()
        > 0;

    if !inserted {
        let previous: Option<(
            DateTime<Utc>,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
        )> = sqlx::query_as(
            "SELECT i.source_updated_at, i.imported_result_hash, p.result, p.updated_at, p.status
                 FROM mobile_summary_imports i LEFT JOIN summary_processes p USING (meeting_id)
                 WHERE i.meeting_id = ?",
        )
        .bind(&meeting_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(storage_error)?;
        let (source_updated_at, baseline, current, revision, status) =
            previous.ok_or("A desktop meeting already uses this meeting ID")?;
        if transfer.updated_at <= source_updated_at {
            return Ok(ImportOutcome::AlreadyImported { meeting_id });
        }
        if status.as_deref().is_some_and(|status| {
            status.eq_ignore_ascii_case("pending") || status.eq_ignore_ascii_case("processing")
        }) {
            return Err(
                "Wait for current summary generation to finish before importing this meeting"
                    .into(),
            );
        }
        if current.as_deref().map(hash).as_deref() != Some(baseline.as_str()) {
            let expected = hash(
                &serde_json::json!([
                    revision,
                    current.as_deref().map(hash),
                    status,
                    hash(contents)
                ])
                .to_string(),
            );
            if confirmation != Some(expected.as_str()) {
                return Ok(ImportOutcome::ConfirmReplace {
                    confirmation: expected,
                });
            }
        }
        sqlx::query("UPDATE meetings SET updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(&meeting_id)
            .execute(&mut *transaction)
            .await
            .map_err(storage_error)?;
    }

    sqlx::query(
        "INSERT INTO summary_processes (meeting_id, status, result, created_at, updated_at, end_time)
         VALUES (?, 'completed', ?, ?, ?, ?)
         ON CONFLICT(meeting_id) DO UPDATE SET status = 'completed', result = excluded.result,
           updated_at = excluded.updated_at, end_time = excluded.end_time, error = NULL,
           start_time = NULL, result_backup = NULL, result_backup_timestamp = NULL",
    )
    .bind(&meeting_id)
    .bind(&result)
    .bind(now)
    .bind(now)
    .bind(now)
    .execute(&mut *transaction)
    .await
    .map_err(storage_error)?;
    sqlx::query(
        "INSERT INTO mobile_summary_imports (meeting_id, source_updated_at, imported_result_hash)
         VALUES (?, ?, ?)
         ON CONFLICT(meeting_id) DO UPDATE SET source_updated_at = excluded.source_updated_at,
           imported_result_hash = excluded.imported_result_hash",
    )
    .bind(&meeting_id)
    .bind(transfer.updated_at)
    .bind(hash(&result))
    .execute(&mut *transaction)
    .await
    .map_err(storage_error)?;
    transaction.commit().await.map_err(storage_error)?;
    Ok(ImportOutcome::Imported { meeting_id })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::repositories::summary::SummaryProcessesRepository;

    const MEETING_ID: &str = "12345678-1234-4234-9234-1234567890aa";

    fn sample(updated_at: &str, overview: &str) -> String {
        serde_json::json!({
            "version": 1,
            "meetingId": MEETING_ID,
            "title": "Synthetic planning meeting",
            "meetingDate": "2026-12-15T12:00:00.123Z",
            "updatedAt": updated_at,
            "summary": {
                "overview": overview,
                "decisions": ["Review the draft"],
                "actionItems": ["Send a draft"]
            }
        })
        .to_string()
    }

    async fn import(pool: &SqlitePool, json: &str, confirmation: Option<&str>) -> ImportOutcome {
        import_summary(pool, Transfer::parse(json).unwrap(), json, confirmation)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn imports_without_transcripts_and_protects_local_edits() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        let first = sample("2026-12-15T12:00:01.123Z", "First");
        let next = sample("2026-12-15T12:00:01.124Z", "Second");

        assert!(matches!(
            import(&pool, &first, None).await,
            ImportOutcome::Imported { .. }
        ));
        assert!(matches!(
            import(&pool, &first, None).await,
            ImportOutcome::AlreadyImported { .. }
        ));
        let process = SummaryProcessesRepository::get_summary_data_for_meeting(&pool, MEETING_ID)
            .await
            .unwrap()
            .unwrap();
        assert!(process.result.unwrap().contains("First"));

        let edit = |markdown| serde_json::json!({ "markdown": markdown });
        assert!(SummaryProcessesRepository::update_meeting_summary(
            &pool,
            MEETING_ID,
            &edit("Local edit")
        )
        .await
        .unwrap());
        let ImportOutcome::ConfirmReplace { confirmation } = import(&pool, &next, None).await
        else {
            panic!("Expected confirmation for a locally edited summary");
        };
        assert!(SummaryProcessesRepository::update_meeting_summary(
            &pool,
            MEETING_ID,
            &edit("New local edit")
        )
        .await
        .unwrap());
        let ImportOutcome::ConfirmReplace { confirmation } =
            import(&pool, &next, Some(&confirmation)).await
        else {
            panic!("Expected a new confirmation after the latest local edit");
        };
        assert!(matches!(
            import(&pool, &next, Some(&confirmation)).await,
            ImportOutcome::Imported { .. }
        ));
        assert!(matches!(
            import(&pool, &first, None).await,
            ImportOutcome::AlreadyImported { .. }
        ));
        let process = SummaryProcessesRepository::get_summary_data_for_meeting(&pool, MEETING_ID)
            .await
            .unwrap()
            .unwrap();
        assert!(process.result.unwrap().contains("Second"));
    }

    #[test]
    fn rejects_missing_fields_and_empty_summaries() {
        assert!(Transfer::parse("{}").is_err());
        assert!(Transfer::parse(&sample("2026-12-15T12:00:01Z", " ")).is_err());
        assert!(Transfer::parse(&sample("2026-12-14T12:00:01Z", "Summary")).is_err());
    }
}
