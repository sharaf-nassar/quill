<!-- quill-managed:pi:start -->

## Quill tools in Pi

These instructions apply only in Pi. Quill tool guidance for Claude Code or Codex elsewhere in this file does not apply in Pi.

- When `quill_search_history` is available, use it for past-session lookups instead of reading raw Pi session JSONL.
<!-- quill-template:pi:context -->
- When the Pi working-context tools are available, use `quill_execute` for commands likely to produce large output and `quill_fetch_and_index` to read and index large web pages or text downloads instead of dumping their contents into the conversation.
- Use `quill_search_context` to find relevant indexed excerpts and `quill_get_context_source` to read bounded content by reference.
<!-- quill-managed:pi:end -->
