//! Pi copies native entries, sometimes re-chaining their parent ids. Keep the
//! search documents intact and elect one owner only for matching analytics.

use std::collections::{HashMap, HashSet};

use rusqlite::{Transaction, params};

pub(super) fn adjust_compacted_hours(
    tx: &Transaction<'_>,
    key: &str,
    direction: i64,
) -> rusqlite::Result<()> {
    adjust_compacted_hours_inner(tx, key, direction, false)
}

// token_hourly also contains unrelated hook reports, with no source key. Only
// replace this source's contribution, excluding snapshots still present in a
// legacy split hour. During refold, skip the whole source/hour if any model
// was pruned: snapshots have no model key to separate their contributions.
fn adjust_compacted_hours_inner(
    tx: &Transaction<'_>,
    key: &str,
    direction: i64,
    preserve_pruned_source_hours: bool,
) -> rusqlite::Result<()> {
    tx.execute(
        "WITH contribution AS (
            SELECT strftime('%Y-%m-%dT%H:00:00Z', h.hour_utc / 1000, 'unixepoch') AS bucket,
                   s.hostname, h.input_tokens, h.output_tokens, h.cache_creation_tokens,
                   h.cache_read_tokens, h.turn_count
            FROM model_usage_hourly h JOIN model_observation_sources s
              ON s.provider=h.provider AND s.source_key=h.source_key
            WHERE h.provider='pi' AND h.source_key=?1 AND h.raw_pruned=0
            UNION ALL
            SELECT strftime('%Y-%m-%dT%H:00:00Z', t.timestamp), t.hostname,
                   -t.input_tokens, -t.output_tokens, -t.cache_creation_input_tokens,
                   -t.cache_read_input_tokens, -(t.observation_kind='turn')
            FROM model_observation_sources s JOIN token_snapshots t
              ON t.provider=s.provider AND t.hostname=s.hostname AND t.session_id=s.analytics_session_id
            WHERE ?2 < 0 AND s.provider='pi' AND s.source_key=?1
         ), totals AS (
            SELECT bucket, hostname, SUM(input_tokens) AS i, SUM(output_tokens) AS o,
                   SUM(cache_creation_tokens) AS c, SUM(cache_read_tokens) AS r, SUM(turn_count) AS n
            FROM contribution GROUP BY bucket, hostname
         )
         UPDATE token_hourly AS t SET
             total_input = total_input + ?2 * i, total_output = total_output + ?2 * o,
             total_cache_creation = total_cache_creation + ?2 * c,
             total_cache_read = total_cache_read + ?2 * r, turn_count = turn_count + ?2 * n
         FROM totals WHERE t.id=(
             SELECT id FROM token_hourly
             WHERE provider='pi' AND hostname=totals.hostname AND hour=totals.bucket)
           AND (?3 = 0 OR NOT EXISTS (
               SELECT 1 FROM model_usage_hourly AS p
               WHERE p.provider='pi' AND p.source_key=?1 AND p.raw_pruned=1
                 AND p.hour_utc=unixepoch(t.hour) * 1000))
           AND MIN(i,o,c,r,n) >= 0 AND (i+o+c+r+n) > 0
           AND MIN(total_input+?2*i, total_output+?2*o, total_cache_creation+?2*c,
                   total_cache_read+?2*r, turn_count+?2*n) >= 0",
        params![key, direction, preserve_pruned_source_hours],
    )?;
    Ok(())
}

// A source can be the only surviving copy. Remember just the dependency, not
// another copy of its rows. A disappearing owner rearms the dependent files.
pub(super) fn release_owner(tx: &Transaction<'_>, key: &str) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE transcript_analytics_sources
         SET mtime_ns = NULL, size_bytes = NULL, content_sha256 = NULL
         WHERE provider = 'pi' AND source_kind = 'transcript'
           AND processing_status != 'suppressed' AND suppressed_sha256 IS NULL
           AND source_key IN (SELECT source_key FROM pi_fork_copies WHERE owner_key = ?1)",
        [key],
    )?;
    tx.execute("DELETE FROM pi_fork_copies WHERE owner_key = ?1", [key])?;
    Ok(())
}

// Compare old identities only on owners with dependents. Ordinary appends must
// not make every historical fork replay on the next recovery pass.
const OWNED_ENTRIES: &str = "SELECT 'usage', event_uuid, observed_at_ms,
            json_array(observation_kind, raw_model_id, input_tokens, output_tokens,
                       cache_creation_tokens, cache_read_tokens, reasoning_tokens, tokens_before,
                       stop_reason, had_error, input_cost, output_cost, cache_read_cost,
                       cache_write_cost, total_cost)
     FROM model_usage_observations WHERE provider='pi' AND source_key=?1
     UNION ALL SELECT 'action', action_key, timestamp,
                      json_array(message_id, tool_name, summary, file_path, full_input)
     FROM tool_actions WHERE provider='pi' AND source_key=?1
     UNION ALL SELECT 'skill', message_id, timestamp, json_array(skill_path, skill_name, tool_name)
     FROM skill_usages WHERE provider='pi' AND source_key=?1";

pub(super) fn before_replace(tx: &Transaction<'_>, key: &str) -> rusqlite::Result<bool> {
    adjust_compacted_hours_inner(tx, key, -1, true)?;
    tx.execute("DELETE FROM pi_fork_copies WHERE source_key = ?1", [key])?;
    let has_copies = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pi_fork_copies WHERE owner_key = ?1)",
        [key],
        |row| row.get(0),
    )?;
    if has_copies {
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS pi_previous_entries(kind, id, time, evidence);",
        )?;
        tx.execute(
            &format!("INSERT INTO pi_previous_entries {OWNED_ENTRIES}"),
            [key],
        )?;
    }
    Ok(has_copies)
}

#[derive(Clone, Copy)]
enum Evidence {
    Usage,
    Action,
    Skill,
}

struct Match {
    family: Evidence,
    incoming: i64,
    other: i64,
    entry: String,
    at_ms: i64,
    other_header: i64,
}

// Drive each join from this source, probing peers by indexed timestamp or
// message id. A Pi entry id alone is only 32 random bits, local to its tree.
fn matches(tx: &Transaction<'_>, key: &str) -> rusqlite::Result<HashMap<String, Vec<Match>>> {
    let mut peers = HashMap::<String, Vec<Match>>::new();
    for (family, table, index, identity, same) in [
        (
            Evidence::Usage,
            "model_usage_observations",
            "idx_pi_observation_entry",
            "a.event_uuid, a.observed_at_ms",
            "b.observed_at_ms = a.observed_at_ms AND b.event_uuid = a.event_uuid
          AND b.observation_kind = a.observation_kind AND b.raw_model_id IS a.raw_model_id
          AND b.input_tokens IS a.input_tokens AND b.output_tokens IS a.output_tokens
          AND b.cache_creation_tokens IS a.cache_creation_tokens AND b.cache_read_tokens IS a.cache_read_tokens
          AND b.reasoning_tokens IS a.reasoning_tokens AND b.tokens_before IS a.tokens_before
          AND b.stop_reason IS a.stop_reason AND b.had_error IS a.had_error
          AND b.input_cost IS a.input_cost AND b.output_cost IS a.output_cost
          AND b.cache_read_cost IS a.cache_read_cost AND b.cache_write_cost IS a.cache_write_cost
          AND b.total_cost IS a.total_cost",
        ),
        (
            Evidence::Action,
            "tool_actions",
            "idx_tool_actions_message",
            "a.message_id, a.timestamp",
            "b.message_id = a.message_id AND b.timestamp = a.timestamp
          AND b.action_key = a.action_key AND b.tool_name = a.tool_name
          AND b.summary = a.summary AND b.file_path IS a.file_path AND b.full_input IS a.full_input",
        ),
        (
            Evidence::Skill,
            "skill_usages",
            "idx_skill_usages_provider_ts",
            "a.message_id, a.timestamp",
            "b.timestamp = a.timestamp AND b.message_id = a.message_id
          AND b.skill_path = a.skill_path AND b.skill_name = a.skill_name AND b.tool_name IS a.tool_name",
        ),
    ] {
        let mut stmt = tx.prepare_cached(&format!(
            "SELECT a.id, b.id, {identity}, b.source_key, s.pi_header_at_ms
             FROM {table} a CROSS JOIN {table} b INDEXED BY {index}
             CROSS JOIN transcript_analytics_sources s
             WHERE a.provider = 'pi' AND a.source_key = ?1
               AND b.provider = 'pi' AND b.source_key != ?1 AND {same}
               AND s.provider = 'pi' AND s.source_key = b.source_key AND s.source_kind='transcript'
               AND s.pi_header_at_ms IS NOT NULL AND s.suppressed_sha256 IS NULL
               AND s.processing_status != 'suppressed'"
        ))?;
        let mut rows = stmt.query([key])?;
        while let Some(row) = rows.next()? {
            let other = row.get::<_, String>(4)?;
            // Canonical Pi keys end in :hex(session), after the normalized host.
            if other.rsplit_once(':').map(|p| p.0) != key.rsplit_once(':').map(|p| p.0) {
                continue;
            }
            let entry: String = row.get(2)?;
            if entry.is_empty() {
                continue;
            }
            let at_ms = match family {
                Evidence::Usage => row.get(3)?,
                _ => {
                    let timestamp: String = row.get(3)?;
                    let Ok(time) = chrono::DateTime::parse_from_rfc3339(&timestamp) else {
                        continue;
                    };
                    time.timestamp_millis()
                }
            };
            peers.entry(other).or_default().push(Match {
                family,
                incoming: row.get(0)?,
                other: row.get(1)?,
                entry,
                at_ms,
                other_header: row.get(5)?,
            });
        }
    }
    Ok(peers)
}

// @lat: [[pi-model-usage-tests#Pi Model Usage Test Specs#Forked Session Usage And Upgrade Replay]]
pub(super) fn reconcile(
    tx: &Transaction<'_>,
    key: &str,
    header: Option<i64>,
    had_copies: bool,
) -> rusqlite::Result<()> {
    let mut refold = HashSet::from([key.to_owned()]);
    if let Some(header) = header {
        for (other, rows) in matches(tx, key)? {
            let shared_history = rows.iter().any(|row| row.entry != rows[0].entry);
            let mut linked = false;
            for row in rows {
                let native_id =
                    row.entry.len() == 8 && row.entry.bytes().all(|b| b.is_ascii_hexdigit());
                if !native_id && !shared_history && row.at_ms >= header.max(row.other_header) {
                    continue;
                }
                // An original beats an orphan copy even when it arrives later.
                let (owner, copy, id) = if (header, key) < (row.other_header, other.as_str()) {
                    (key, other.as_str(), row.other)
                } else {
                    (other.as_str(), key, row.incoming)
                };
                if !linked {
                    if copy != key {
                        release_owner(tx, copy)?;
                    }
                    tx.execute(
                        "INSERT OR IGNORE INTO pi_fork_copies(source_key, owner_key) VALUES (?1, ?2)",
                        [copy, owner],
                    )?;
                    linked = true;
                }
                let delete = match row.family {
                    Evidence::Usage => {
                        if refold.insert(copy.to_owned()) {
                            adjust_compacted_hours_inner(tx, copy, -1, true)?;
                        }
                        "DELETE FROM model_usage_observations WHERE id=?1"
                    }
                    Evidence::Action => "DELETE FROM tool_actions WHERE id=?1",
                    Evidence::Skill => "DELETE FROM skill_usages WHERE id=?1",
                };
                tx.prepare_cached(delete)?.execute([id])?;
            }
        }
    }
    if had_copies {
        let lost = tx.query_row(
            &format!(
                "SELECT EXISTS(SELECT * FROM pi_previous_entries
                                   EXCEPT SELECT * FROM ({OWNED_ENTRIES}))"
            ),
            [key],
            |row| row.get::<_, bool>(0),
        )?;
        tx.execute("DELETE FROM pi_previous_entries", [])?;
        if lost {
            release_owner(tx, key)?;
        }
    }
    for source in refold {
        refold_usage(tx, &source)?;
    }
    Ok(())
}

// Derive every counter from rows which actually survived source-local uniqueness
// and fork election. Pruned model hours are never rewritten from partial raw data.
fn refold_usage(tx: &Transaction<'_>, key: &str) -> rusqlite::Result<()> {
    let (session, host): (String, String) = tx.query_row(
        "UPDATE model_observation_sources SET
            (observation_count, first_activity_at_ms, last_activity_at_ms) = (
                SELECT COUNT(*), MIN(observed_at_ms), MAX(observed_at_ms)
                FROM model_usage_observations WHERE provider='pi' AND source_key=?1)
         WHERE provider='pi' AND source_key=?1 RETURNING analytics_session_id, hostname",
        [key],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    tx.execute(
        "DELETE FROM model_usage_hourly WHERE provider='pi' AND source_key=?1 AND raw_pruned=0",
        [key],
    )?;
    super::fold_source_model_hourly(tx, "pi", key, Some(&session))?;
    adjust_compacted_hours_inner(tx, key, 1, true)?;
    // Leave the matching legacy suffix for normal token cleanup to fold.
    tx.execute(
        "DELETE FROM token_snapshots AS t WHERE provider='pi' AND session_id=?1 AND hostname=?2
           AND NOT EXISTS (
               SELECT 1 FROM token_hourly AS h JOIN model_usage_hourly AS p
                 ON p.provider=h.provider AND p.hour_utc=unixepoch(h.hour) * 1000
               WHERE h.provider='pi' AND h.hostname=t.hostname
                 AND h.hour=strftime('%Y-%m-%dT%H:00:00Z', t.timestamp)
                 AND p.source_key=?3 AND p.raw_pruned=1)",
        params![session, host, key],
    )?;
    // Snapshot schema 48 has just turn and non-turn ('summary') buckets. Native
    // standalone usage stays 'token' in model observations and hourly counts.
    tx.execute(
        "INSERT INTO token_snapshots (
             provider, session_id, hostname, timestamp, observation_kind, input_tokens,
             output_tokens, cache_creation_input_tokens, cache_read_input_tokens, cwd)
         SELECT provider, analytics_session_id, hostname,
                strftime('%Y-%m-%dT%H:%M:%fZ', observed_at_ms / 1000.0, 'unixepoch'),
                CASE WHEN observation_kind='turn' THEN 'turn' ELSE 'summary' END,
                input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens, cwd
         FROM model_usage_observations AS obs
         WHERE provider='pi' AND source_key=?1 AND NOT EXISTS (
             SELECT 1 FROM token_hourly h WHERE h.provider='pi' AND h.hostname=obs.hostname
               AND h.hour=strftime('%Y-%m-%dT%H:00:00Z', obs.observed_at_ms / 1000, 'unixepoch'))",
        [key],
    )?;
    Ok(())
}
