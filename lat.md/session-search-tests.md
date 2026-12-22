---
lat:
  require-code-mention: true
---
# Session Search Test Specs

These tests pin Pi conversation-role filtering, provider-native search roles, injected-context indexing, session-name enrichment, bounded model-facing results, and concurrency-safe Tantivy resource use.

## Index Test Resource Budget

Production `SessionIndex::open_or_create` retains its 50 MB Tantivy writer heap. Index tests use a 15 MB writer heap so independent temporary indexes remain safe under default test parallelism.

The shared test opener selects one Tantivy writer worker instead of production's three.

## Conversation Role Guard

Pi search admits only user, assistant, and `custom_message` documents, while Claude and Codex keep intentional provider-native roles such as Codex collaboration senders.

`sessions::tests::search_excludes_non_conversation_roles` pins the excluded legacy roles and the retained provider-native ones.

## Injected Context Search

Pi `custom_message` entries index as `custom_message` documents in source order, carrying their `customType` as searchable `custom_type` metadata and their bounded content.

`display:false` entries index the same way because `display` governs Pi's TUI only. They emit no session or runtime event, and non-context `custom` entries — including `quill-tracking` — stay out of search. `sessions::tests::pi_custom_messages_index_with_their_custom_type_and_emit_no_events` pins ordering, role, `custom_type` search, event silence, and the negative cases.

## Injected Context Analytics Neutrality

Adding `custom_message` entries to a Pi source changes no session event, response time, or tool row.

`transcript_analytics::tests::pi_custom_messages_leave_runtime_and_turn_evidence_unchanged` compares one source with and without injected context and requires identical evidence.

## Pi Session Name Capture

The last `session_info` name by source ordinal persists to the source's registry row, and a cleared name clears it.

`transcript_analytics::tests::pi_session_name_takes_the_last_info_entry_and_clears_when_emptied` pins last-wins capture, persistence through atomic snapshot replacement, and convergence to NULL on rename to an empty name.

## Session Name Response Enrichment

Search hits and session context carry a nullable `session_name` joined from the analytics registry after the index query, never from a stored document.

Lookups are deduplicated per response and chunked, so a page costs a bounded number of indexed reads and a batch wider than one chunk keeps its tail. `storage::tests::session_name_enrichment_uses_one_bounded_registry_lookup` pins per-provider resolution, absent names staying NULL, and the chunk boundary.

## Schema Migration Measurement

Schema-10 preservation-first migration cost is measured on a synthetic v9-shaped index using the pinned audit-window manifest, not asserted as a timing gate.

`sessions::tests::measure_session_index_schema_migration_on_pinned_corpus` seeds 14,030 documents, including 655 injected-context documents, migrates them through the production staging path, and reports wall time. Current evidence and migration limits live in [[pipeline-search-tests]]. Historical schema-8 rebuild evidence remains in `specs/030-pi-analytics-migration-measurement.md`.

## Registry Backed Context Lookup

Result context resolves a Pi hit or a Claude sub-agent chain to its exact retained transcript through the analytics source registry, never by walking or parsing the corpus.

`sessions::tests::registry_lookup_resolves_pi_and_subagent_chains_without_walking` registers one Pi source and one Claude sub-agent through live reconciliation, then requires the Pi header id and the agent chain id each to resolve to their own canonical path and an unknown id to resolve to nothing. `sessions::tests::claude_parent_lookup_resolves_by_filename_without_reading_transcripts` pins the one non-registry fallback: a Claude parent resolves by its `<session-id>.jsonl` name, and a sub-agent chain id or a missing id does not.

## Compact AI Results

Compact search returns snippets and identity fields, including nullable `session_name`, within 32 KiB. Absolute Pi project paths remain exact so returned hits can be used as filters.

`sessions::tests::compact_search_results_omit_content_and_obey_byte_budget` pins both bounds.

## Pi Project Facets And Checkpoints

Pi indexes the session header's absolute cwd as one project facet so hits and facet counts agree on the literal path.

The exact cwd filter distinguishes same-named directories; the previous basename filter can still select both. `sessions::tests::absolute_project_filter_distinguishes_same_named_directories` pins the facet counts and both filters.

An outdated retained Pi search checkpoint triggers one replacement without touching pushed documents or invalidating other providers. `sessions::tests::startup_scan_indexes_persisted_pi_without_notify` pins the refresh and subsequent skip with unchanged transcript bytes. The Search checkpoint is independent of the SQLite analytics checkpoint.

A Pi Search rejection from before the current Pi index version is retried even when the transcript is unchanged, so parser changes such as `custom_message` normalization can recover previously rejected sources. A successful replacement clears the rejection. A stable permanent failure records a rejection at the current version and is skipped on subsequent sweeps until the path, fingerprint, rejection policy, or Pi index version changes. Other providers keep their existing rejection checks. `transcript_analytics::tests::rejected_versions_preserve_success_and_rearm_on_change` covers unchanged rejection across reopen, preservation of the last successful Search checkpoint, and recovery after a source change.

## Pi Code Change Attempts

Assistant proposals from errored, aborted, or token-limited responses do not become actions or search metadata.

`sessions::tests::tool_call_waits_classify_by_name_and_unexecuted_pi_calls_are_output` pins their exclusion while retaining the model output event.

A Pi write or edit contributes modified files and input-derived line counts only when its last matching result succeeds. Failed and missing results leave searchable attempts with zero lines, no modified file, and a separate category so raw and retained SQLite code statistics exclude them while general tool counts include them. `sessions::tests::pi_tool_result_evidence_is_bounded_and_last_write_wins` pins result correlation and both kinds of attempts; `server::observed_subagent_tests::pi_notify_persists_tool_actions_with_line_counts_and_skill_reads` exercises successful line counts through the SQLite reader.
