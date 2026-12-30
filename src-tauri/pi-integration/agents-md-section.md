<!-- quill-managed:pi:start -->

## Quill tools in Pi

These instructions apply only in Pi. Quill tool guidance for Claude Code or Codex elsewhere in this file does not apply in Pi.

- When `quill_search_history` is available, use it for past-session lookups instead of reading raw Pi session JSONL.
<!-- quill-template:pi:context -->
- When the Pi working-context tools are available, use `quill_execute` for large command output and `quill_fetch_and_index` first for plain public web text, once per distinct URL. Keep GitHub, PDF, media and authenticated requests on their native tools.
- For Quill results, reuse `source_ref` (under `indexed` on fresh fetches) with `quill_search_context` for excerpts and `quill_get_context_source` for bounded reads. After a fetch failure, correct bad URLs or retry that URL separately with a native reader if it can help.
<!-- quill-managed:pi:end -->
