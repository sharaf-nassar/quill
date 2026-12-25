//! A complete inventory can retire only files still absent beneath the same root.

use std::collections::HashSet;
use std::path::{Component, Path};

use rusqlite::{TransactionBehavior, params};

use super::{
    ModelSourcePruneResult, Storage, bump_model_data_revision,
    bump_rollup_generation_in_transaction, model_source_path_from_storage,
};
use crate::integrations::IntegrationProvider;
use crate::model_usage::{CompletedModelSourceRoot, ModelUsageRunnerPermit};
use crate::sessions::{ProviderRootEnumerationOutcome, ProviderSourceRoot};

pub(crate) const ARCHIVED_SOURCE: &str = "Transcript removed; historical model usage retained.";
const UNCHANGED: ModelSourcePruneResult = ModelSourcePruneResult {
    data_changed: false,
    sources_pruned: 0,
};

fn still_absent(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    if relative.as_os_str().is_empty()
        || !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return false;
    }
    // A dangling or redirected ancestor is not evidence that its subtree vanished.
    for ancestor in path.ancestors() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                return ancestor != path
                    && metadata.is_dir()
                    && std::fs::canonicalize(ancestor).is_ok_and(|current| current == ancestor);
            }
            Err(error) if ancestor != root && error.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return false,
        }
    }
    false
}

impl Storage {
    pub(crate) fn prune_model_sources_for_completed_root(
        &self,
        root: &CompletedModelSourceRoot,
    ) -> Result<ModelSourcePruneResult, String> {
        self.prune_absent_model_sources(
            root.provider(),
            root.source_root_key(),
            root.resolved_root_path(),
            root.canonical_root_path(),
            Some(root.generation()),
            |_| false,
        )
    }

    pub(crate) fn prune_model_sources_for_inventory(
        &self,
        root: &ProviderSourceRoot,
        _permit: &mut ModelUsageRunnerPermit,
    ) -> Result<ModelSourcePruneResult, String> {
        if root.outcome != ProviderRootEnumerationOutcome::Complete
            || !matches!(
                root.provider,
                IntegrationProvider::Claude | IntegrationProvider::Codex
            )
        {
            return Ok(UNCHANGED);
        }
        let present: HashSet<_> = root.sources.iter().map(|s| s.source_key.as_str()).collect();
        self.prune_absent_model_sources(
            root.provider,
            root.source_root_key,
            &root.resolved_root_path,
            root.canonical_root_path.as_deref(),
            None,
            |key| present.contains(key),
        )
    }

    fn prune_absent_model_sources(
        &self,
        provider: IntegrationProvider,
        root_key: &str,
        resolved: &Path,
        canonical: Option<&Path>,
        generation: Option<i64>,
        present: impl Fn(&str) -> bool,
    ) -> Result<ModelSourcePruneResult, String> {
        let Some(canonical) = canonical else {
            return Ok(UNCHANGED);
        };
        if !matches!(
            provider,
            IntegrationProvider::Claude | IntegrationProvider::Codex
        ) {
            return Ok(UNCHANGED);
        }
        let provider = provider.as_str();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| format!("Begin model source prune: {e}"))?;
        let mut stmt = tx
            .prepare_cached(
                "SELECT source_key, source_path FROM model_observation_sources
             WHERE provider=?1 AND source_root_key=?2 AND (?3 IS NULL OR seen_generation < ?3)
               AND processing_status != 'suppressed' AND suppressed_sha256 IS NULL
               AND NOT (processing_status = 'stale' AND last_error IS ?4)",
            )
            .map_err(|e| format!("Prepare model prune inventory: {e}"))?;
        let candidates: Vec<(String, String)> = stmt
            .query_map(
                params![provider, root_key, generation, ARCHIVED_SOURCE],
                |row| {
                    let key: String = row.get(0)?;
                    if present(&key) {
                        Ok(None)
                    } else {
                        Ok(Some((key, row.get(1)?)))
                    }
                },
            )
            .and_then(|rows| rows.filter_map(Result::transpose).collect())
            .map_err(|e| format!("Read model prune inventory: {e}"))?;
        drop(stmt);
        let mut removed = Vec::new();
        let mut rollups_changed = false;
        for (key, stored_path) in candidates {
            let path = model_source_path_from_storage(&stored_path)?;
            if !still_absent(canonical, &path) {
                continue;
            }
            super::tokens::remove_source(&tx, provider, &key)
                .map_err(|e| format!("Remove absent model source tokens: {e}"))?;
            tx.execute(
                "DELETE FROM model_usage_observations WHERE provider=?1 AND source_key=?2",
                params![provider, key],
            )
            .map_err(|e| format!("Remove absent model observations: {e}"))?;
            rollups_changed |= tx.execute(
                "DELETE FROM model_usage_hourly WHERE provider=?1 AND source_key=?2 AND raw_pruned=0",
                params![provider, key],
            ).map_err(|e| format!("Remove absent model source rollups: {e}"))? != 0;
            if provider == "codex" {
                super::tokens::rearm_codex_forks(&tx, &key, None)
                    .map_err(|e| format!("Rearm removed Codex descendants: {e}"))?;
                tx.execute("DELETE FROM codex_fork_prefixes WHERE child=?1", [&key])
                    .map_err(|e| format!("Remove Codex fork proofs: {e}"))?;
            } else {
                tx.execute(
                    "UPDATE model_observation_sources SET processing_status='stale'
                     WHERE provider=?1 AND source_root_key=?3 AND processing_status='ok'
                       AND suppressed_sha256 IS NULL AND parent_chain_id=(
                         SELECT chain_id FROM model_observation_sources WHERE provider=?1 AND source_key=?2)",
                    params![provider, key, root_key],
                ).map_err(|e| format!("Rearm removed model source descendants: {e}"))?;
            }
            let deleted = tx.execute(
                "DELETE FROM model_observation_sources WHERE provider=?1 AND source_key=?2
                 AND NOT EXISTS (SELECT 1 FROM model_usage_hourly WHERE provider=?1 AND source_key=?2 AND raw_pruned=1)",
                params![provider, key],
            ).map_err(|e| format!("Remove absent model source owner: {e}"))?;
            if deleted == 0 {
                // Historical rollups join this owner. Retain its identity and suppression hash
                // baseline, but require a full replacement if the path comes back unchanged.
                tx.execute(
                    "UPDATE model_observation_sources SET processing_status='stale', last_error=?3,
                         mtime_ns=NULL, size_bytes=NULL, observation_count=0, rejection=NULL
                     WHERE provider=?1 AND source_key=?2",
                    params![provider, key, ARCHIVED_SOURCE],
                )
                .map_err(|e| format!("Retain archived model source owner: {e}"))?;
            }
            removed.push(path);
        }
        if removed.is_empty() {
            return Ok(UNCHANGED);
        }
        if rollups_changed {
            bump_rollup_generation_in_transaction(&tx)?;
        }
        bump_model_data_revision(&tx)?;
        if !std::fs::canonicalize(resolved).is_ok_and(|root| root == canonical)
            || !removed.iter().all(|path| still_absent(canonical, path))
        {
            return Ok(UNCHANGED); // Roll back the whole root if its absence proof changed.
        }
        tx.commit()
            .map_err(|e| format!("Commit model source prune: {e}"))?;
        drop(conn);
        self.clear_analytics_caches();
        Ok(ModelSourcePruneResult {
            data_changed: true,
            sources_pruned: removed.len(),
        })
    }
}
