//! Project committed model evidence into the existing token readers. Empty
//! hourly owners are frozen legacy buckets or Pi. Keyed fallback reports keep
//! distinct owners so retained ingestion can withdraw one even after compaction.
use super::{Storage, table_has_column};
use crate::model_usage::{CodexParentHistory, CodexPrefixRow, ObservationKind};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

pub(super) fn migrate(conn: &mut Connection) -> rusqlite::Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !table_has_column(&tx, "token_snapshots", "source_key") {
        tx.execute_batch(
            "ALTER TABLE token_snapshots ADD COLUMN source_key TEXT NOT NULL DEFAULT '';",
        )?;
    }
    if !table_has_column(&tx, "token_hourly", "source_key") {
        // Old buckets have no session provenance. Never subtract a guessed
        // contribution from them, or add a transcript on top of that hour.
        tx.execute_batch(
            "ALTER TABLE token_hourly RENAME TO token_hourly_v54;
             CREATE TABLE token_hourly (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, hour TEXT NOT NULL,
                 provider TEXT NOT NULL DEFAULT 'claude', hostname TEXT NOT NULL DEFAULT 'local',
                 total_input INTEGER NOT NULL, total_output INTEGER NOT NULL,
                 total_cache_creation INTEGER NOT NULL DEFAULT 0,
                 total_cache_read INTEGER NOT NULL DEFAULT 0, turn_count INTEGER NOT NULL,
                 source_key TEXT NOT NULL DEFAULT '', UNIQUE(hour, hostname, provider, source_key));
             INSERT INTO token_hourly (id,hour,provider,hostname,total_input,total_output,
                                       total_cache_creation,total_cache_read,turn_count)
             SELECT id,hour,provider,hostname,total_input,total_output,
                    total_cache_creation,total_cache_read,turn_count FROM token_hourly_v54;
             DROP TABLE token_hourly_v54;
             CREATE INDEX idx_token_hourly_hour ON token_hourly(hour);",
        )?;
    }
    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_token_owner ON token_snapshots(provider,source_key,timestamp);
         CREATE INDEX IF NOT EXISTS idx_token_hour_owner ON token_hourly(provider,source_key,hour);
         CREATE INDEX IF NOT EXISTS idx_pruned_model_hours ON model_usage_hourly(provider,source_key,hour_utc) WHERE raw_pruned=1;
         CREATE INDEX IF NOT EXISTS idx_codex_children ON model_observation_sources(provider,parent_chain_id);
         CREATE TABLE IF NOT EXISTS codex_fork_prefixes (
             child TEXT NOT NULL, owner TEXT NOT NULL, start INTEGER NOT NULL, copied INTEGER NOT NULL,
             PRIMARY KEY(child,owner)
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS idx_codex_prefix_owner ON codex_fork_prefixes(owner);
         CREATE TABLE IF NOT EXISTS token_report_receipts (
             provider TEXT NOT NULL, hostname TEXT NOT NULL, session_id TEXT NOT NULL,
             event_id TEXT NOT NULL, PRIMARY KEY(provider, hostname, session_id, event_id)
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS token_legacy_coverage (
             provider TEXT NOT NULL, hostname TEXT NOT NULL, session_id TEXT NOT NULL,
             through_ms INTEGER NOT NULL, PRIMARY KEY(provider,hostname,session_id)
         ) WITHOUT ROWID;
         INSERT OR IGNORE INTO token_legacy_coverage
         SELECT provider, hostname, session_id, MAX(ROUND((julianday(timestamp)-2440587.5)*86400000))
         FROM token_snapshots WHERE provider IN ('claude','codex') AND source_key=''
         GROUP BY provider, hostname, session_id;
         UPDATE model_observation_sources SET mtime_ns=NULL, size_bytes=NULL,
             content_sha256=NULL, rejection=NULL
         WHERE provider IN ('claude','codex') AND processing_status!='suppressed'
           AND suppressed_sha256 IS NULL;
         UPDATE model_backfill_state SET generation=generation+1, trigger='migration', status='pending',
             total_roots=0, completed_roots=0, failed_roots=0, inventory_complete=0, total_sources=0,
             source_total_published=0, processed_sources=0, failed_sources=0, skipped_sources=0,
             remaining_sources=0, observations_written=0, started_at_ms=NULL,
             updated_at_ms=unixepoch()*1000, finished_at_ms=NULL, last_error=NULL
         WHERE id=1 AND EXISTS(SELECT 1 FROM model_observation_sources
             WHERE provider IN ('claude','codex') AND processing_status!='suppressed' AND suppressed_sha256 IS NULL);
         INSERT INTO schema_version(version) VALUES(55);",
    )?;
    tx.commit()
}

// Replaying one source must not bring closed history back into drilldowns.
pub(super) fn compact(tx: &Transaction<'_>, owner: Option<(&str, &str)>) -> rusqlite::Result<()> {
    let cutoff = (chrono::Utc::now() - chrono::TimeDelta::days(30))
        .format("%Y-%m-%dT%H:00:00")
        .to_string();
    let mut predicate = "timestamp < ?1".to_string();
    let mut args = vec![cutoff.as_str()];
    if let Some((provider, key)) = owner {
        predicate.push_str(" AND provider=?2 AND source_key=?3");
        args.extend([provider, key]);
    }
    // Keep the original unowned buckets fixed after migration. Legacy raw
    // receipts have their own session coverage even after we compact them.
    tx.execute(&format!("INSERT INTO token_hourly (hour,provider,hostname,source_key,
              total_input,total_output,total_cache_creation,total_cache_read,turn_count)
        SELECT strftime('%Y-%m-%dT%H:00:00Z',timestamp), provider, hostname,
               CASE WHEN provider IN ('claude','codex') AND source_key='' THEN 'report' ELSE source_key END,
               SUM(input_tokens), SUM(output_tokens), SUM(cache_creation_input_tokens),
               SUM(cache_read_input_tokens), SUM(observation_kind='turn')
        FROM token_snapshots WHERE {predicate} GROUP BY 1,2,3,4
        ON CONFLICT(hour,hostname,provider,source_key) DO UPDATE SET
            total_input=total_input+excluded.total_input, total_output=total_output+excluded.total_output,
            total_cache_creation=total_cache_creation+excluded.total_cache_creation,
            total_cache_read=total_cache_read+excluded.total_cache_read, turn_count=turn_count+excluded.turn_count"),
        rusqlite::params_from_iter(&args))?;
    tx.execute(
        &format!("DELETE FROM token_snapshots WHERE {predicate}"),
        rusqlite::params_from_iter(&args),
    )?;
    Ok(())
}

// Token cleanup closes whole hours. An hour containing pruned model evidence
// cannot be reconstructed from a surviving suffix, so leave that hour intact.
pub(super) fn remove_source(
    tx: &Transaction<'_>,
    provider: &str,
    key: &str,
) -> rusqlite::Result<()> {
    for (table, time) in [("token_snapshots", "timestamp"), ("token_hourly", "hour")] {
        tx.execute(
            &format!(
                "DELETE FROM {table} AS t WHERE provider=?1 AND source_key=?2
                AND NOT EXISTS (SELECT 1 FROM model_usage_hourly h
                    WHERE h.provider=?1 AND h.source_key=?2 AND h.raw_pruned=1
                      AND h.hour_utc=(unixepoch(t.{time})/3600)*3600000)"
            ),
            params![provider, key],
        )?;
    }
    Ok(())
}

// Legacy clients provide no event key. A prior successful import alone cannot
// prove that a later Stop was covered, especially after a failed refresh.
pub(super) fn legacy_report_covered(
    tx: &Transaction<'_>,
    report: &crate::models::TokenReportPayload,
    timestamp: &str,
) -> rusqlite::Result<bool> {
    let provider = report.provider.as_str();
    if let Some(at) = report.observed_at {
        return tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM model_usage_observations
             WHERE provider=?1 AND hostname=?2 AND source_session_id=?3 AND observed_at_ms=?4
               AND coalesce(input_tokens,0)=?5 AND coalesce(output_tokens,0)=?6
               AND coalesce(cache_creation_tokens,0)=?7 AND coalesce(cache_read_tokens,0)=?8)",
            params![
                provider,
                report.hostname,
                report.session_id,
                at.timestamp_millis(),
                report.input_tokens,
                report.output_tokens,
                report.cache_creation_input_tokens,
                report.cache_read_input_tokens
            ],
            |row| row.get(0),
        );
    }
    // Never advance a blanket legacy cutoff across previously imported turns.
    tx.execute(
        "INSERT INTO token_legacy_coverage(provider,hostname,session_id,through_ms)
         SELECT ?1,?2,?3,ROUND((julianday(?4)-2440587.5)*86400000)
         WHERE NOT EXISTS (SELECT 1 FROM model_observation_sources WHERE provider=?1
             AND hostname=?2 AND source_session_id=?3 AND last_success_at_ms IS NOT NULL)
         ON CONFLICT(provider,hostname,session_id) DO UPDATE SET through_ms=MAX(through_ms,excluded.through_ms)",
        params![provider,report.hostname,report.session_id,timestamp],
    )?;
    Ok(false)
}

const CLAIM_EVENT: &str = "INSERT INTO token_report_receipts(provider,hostname,session_id,event_id)
    VALUES (?1,?2,?3,?4) ON CONFLICT DO NOTHING";

fn report_owner(session: &str, event: &str) -> String {
    format!("report:{}:{session}:{event}", session.len())
}

pub(super) fn claim_report(
    tx: &Transaction<'_>,
    provider: &str,
    host: &str,
    session: &str,
    event: &str,
) -> rusqlite::Result<Option<String>> {
    let inserted = tx
        .prepare_cached(CLAIM_EVENT)?
        .execute(params![provider, host, session, event])?;
    Ok((inserted != 0).then(|| report_owner(session, event)))
}

// A retained import wins in either arrival order. Its receipts also cover
// copied fork history and repeated quota updates that emit no new spend.
fn claim_retained_events(
    tx: &Transaction<'_>,
    source: &super::NormalizedSource,
    watermark_ms: Option<i64>,
) -> rusqlite::Result<()> {
    let (Some(host), Some(session)) = (&source.hostname, &source.source_session_id) else {
        return Ok(());
    };
    let provider = source.provider.as_str();
    let mut claim = tx.prepare_cached(CLAIM_EVENT)?;
    let mut detail = tx.prepare_cached(
        "DELETE FROM token_snapshots WHERE provider=?1 AND source_key=?2 AND hostname=?3",
    )?;
    let mut hourly = tx.prepare_cached(
        "DELETE FROM token_hourly WHERE provider=?1 AND source_key=?2 AND hostname=?3",
    )?;
    for (at, event) in &source.report_ids {
        // A filtered observation cannot replace spend in the independent token ledger.
        if watermark_ms.is_some_and(|cutoff| *at < cutoff) {
            continue;
        }
        if claim.execute(params![provider, host, session, event])? == 0 {
            let owner = report_owner(session, event);
            detail.execute(params![provider, owner, host])?;
            hourly.execute(params![provider, owner, host])?;
        }
    }
    Ok(())
}

pub(super) fn replace_source(
    tx: &Transaction<'_>,
    source: &super::NormalizedSource,
    watermark_ms: Option<i64>,
) -> rusqlite::Result<()> {
    let provider = source.provider.as_str();
    let key = &source.source_key;
    if !matches!(provider, "claude" | "codex") {
        return Ok(());
    }
    claim_retained_events(tx, source, watermark_ms)?;
    remove_source(tx, provider, key)?;
    // A legacy Stop has receipt time, not request identity. Preserve the
    // matching stream through its last receipt rather than guessing overlap.
    tx.execute(
        "INSERT INTO token_snapshots (provider, source_key, session_id, hostname, timestamp,
            observation_kind, input_tokens, output_tokens, cache_creation_input_tokens,
            cache_read_input_tokens, cwd, is_sidechain, agent_id)
         SELECT o.provider, o.source_key, o.analytics_session_id, o.hostname,
            strftime('%Y-%m-%dT%H:%M:%fZ', o.observed_at_ms/1000.0, 'unixepoch'),
            CASE WHEN o.observation_kind='turn' THEN 'turn' ELSE 'summary' END,
            coalesce(o.input_tokens,0), coalesce(o.output_tokens,0),
            coalesce(o.cache_creation_tokens,0), coalesce(o.cache_read_tokens,0),
            coalesce(o.cwd,s.cwd), o.is_sidechain, o.agent_id
         FROM model_usage_observations o JOIN model_observation_sources s USING(provider,source_key)
         WHERE o.provider=?1 AND o.source_key=?2 AND o.hostname IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM model_usage_hourly h
                 WHERE h.provider=?1 AND h.source_key=?2 AND h.raw_pruned=1
                   AND h.hour_utc=(o.observed_at_ms/3600000)*3600000)
           AND NOT EXISTS (SELECT 1 FROM token_hourly h
                 WHERE h.hour=strftime('%Y-%m-%dT%H:00:00Z',o.observed_at_ms/1000,'unixepoch')
                   AND h.hostname=o.hostname AND h.provider=?1 AND h.source_key='')
           AND NOT EXISTS (SELECT 1 FROM token_legacy_coverage t
                 WHERE t.provider=?1 AND t.hostname=o.hostname
                   AND t.session_id IN (o.source_session_id,o.analytics_session_id)
                   AND t.through_ms>=o.observed_at_ms)",
        params![provider, key],
    )?;
    compact(tx, Some((provider, key)))
}

// A crash after committing a changed parent must leave the remaining children
// eligible for recovery, even if none of their file fingerprints changed.
pub(super) fn rearm_codex_forks(
    tx: &Transaction<'_>,
    key: &str,
    chain: Option<&str>,
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM codex_fork_prefixes WHERE owner=?1", [key])?;
    tx.execute("WITH RECURSIVE affected(id) AS (
            SELECT ?2 UNION SELECT chain_id FROM model_observation_sources WHERE provider='codex' AND source_key=?1
            UNION SELECT s.chain_id FROM model_observation_sources s JOIN affected a ON s.parent_chain_id=a.id
                  WHERE s.provider='codex')
        UPDATE model_observation_sources SET processing_status='stale'
        WHERE provider='codex' AND source_key<>?1 AND processing_status='ok' AND suppressed_sha256 IS NULL
          AND parent_chain_id IN (SELECT id FROM affected WHERE id IS NOT NULL)", params![key,chain])?;
    Ok(())
}

pub(super) fn record_codex_replay(
    tx: &Transaction<'_>,
    source: &super::NormalizedSource,
) -> rusqlite::Result<()> {
    if source.codex_replay.history_changed {
        rearm_codex_forks(tx, &source.source_key, source.chain_id.as_deref())?;
    }
    tx.execute(
        "DELETE FROM codex_fork_prefixes WHERE child=?1",
        [&source.source_key],
    )?;
    let mut start = 0;
    for (owner, count) in &source.codex_replay.prefixes {
        tx.execute(
            "INSERT INTO codex_fork_prefixes(child,owner,start,copied) VALUES (?1,?2,?3,?4)",
            params![source.source_key, owner, start, count],
        )?;
        start += count;
    }
    Ok(())
}

impl Storage {
    pub(crate) fn verified_codex_prefix(
        &self,
        child: &str,
        owner: &str,
        start: usize,
    ) -> Result<Option<usize>, String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT copied FROM codex_fork_prefixes WHERE child=?1 AND owner=?2 AND start=?3",
            params![child, owner, start],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| format!("Read verified Codex prefix: {error}"))
    }

    pub(crate) fn codex_model_prefix(
        &self,
        source_key: &str,
        limit: usize,
    ) -> Result<CodexParentHistory, String> {
        let conn = self.conn.lock().unwrap();
        let owner = conn
            .query_row(
                "SELECT content_sha256, observation_count, first_activity_at_ms,
                    (SELECT value FROM settings WHERE key=?2),
                    EXISTS(SELECT 1 FROM model_usage_hourly WHERE provider='codex'
                           AND source_key=?1 AND raw_pruned=1),
                    (SELECT coalesce(sum(copied),0) FROM codex_fork_prefixes WHERE child=?1)
             FROM model_observation_sources WHERE provider='codex' AND source_key=?1
               AND processing_status IN ('ok','stale') AND suppressed_sha256 IS NULL
               AND last_success_at_ms IS NOT NULL AND last_error IS NOT ?3",
                params![
                    source_key,
                    super::RETENTION_WATERMARK_KEY,
                    super::ARCHIVED_SOURCE
                ],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, usize>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, bool>(4)?,
                        row.get::<_, usize>(5)?,
                    ))
                },
            )
            .optional()
            .map_err(|error| format!("Read Codex prefix owner: {error}"))?;
        let Some((hash, count, first, watermark, pruned, inherited)) = owner else {
            return Ok(CodexParentHistory::Unavailable);
        };
        let missing_prefix = || match hash {
            Some(content_sha256) => CodexParentHistory::Pruned {
                content_sha256,
                inherited,
            },
            None => CodexParentHistory::Unavailable,
        };
        let cutoff = watermark
            .as_deref()
            .and_then(super::parse_watermark_setting)
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(&value).ok());
        if pruned || cutoff.is_some_and(|at| first.is_none_or(|ms| ms < at.timestamp_millis())) {
            return Ok(missing_prefix());
        }
        let mut statement = conn
            .prepare_cached(
                "SELECT observation_kind,turn_id,raw_model_id,input_tokens,output_tokens,
                    cache_creation_tokens,cache_read_tokens
             FROM model_usage_observations WHERE provider='codex' AND source_key=?1
             ORDER BY source_ordinal LIMIT ?2",
            )
            .map_err(|error| format!("Prepare Codex prefix: {error}"))?;
        let rows = statement
            .query_map(params![source_key, limit], |row| {
                let kind = match row.get::<_, String>(0)?.as_str() {
                    "turn" => ObservationKind::Turn,
                    "token" => ObservationKind::Token,
                    "summary" => ObservationKind::Summary,
                    _ => return Err(rusqlite::Error::InvalidQuery),
                };
                Ok(CodexPrefixRow {
                    kind,
                    turn_id: row.get(1)?,
                    raw_model_id: row.get(2)?,
                    input_tokens: row.get(3)?,
                    output_tokens: row.get(4)?,
                    cache_creation_tokens: row.get(5)?,
                    cache_read_tokens: row.get(6)?,
                })
            })
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|error| format!("Read Codex prefix: {error}"))?;
        if rows.len() < count.min(limit) {
            return Ok(missing_prefix());
        }
        Ok(CodexParentHistory::Retained(rows))
    }
}
