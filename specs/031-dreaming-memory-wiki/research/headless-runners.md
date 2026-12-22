# Headless, sandboxed, file-tools-only worker agents: Claude Code, Codex, Pi (as of 2026-11-05)

Scope: how a Rust desktop app (Quill) can run "dreaming" workers. Each analyzer run reads one transcript and edits markdown in one memory directory. One organizer run follows. Requirements per run: file read/write/edit/glob/grep only, no shell/web/MCP, writes confined to the memory directory, turn or budget cap, machine-readable result with usage and cost, and the user's existing subscription login (no API key).

## 0. How to read this document

**Evidence status.** This session had web fetch/search only and no shell. **No CLI was executed**, and no command line below was smoke-tested. Every flag was checked against official docs, source or registry text fetched on 2026-11-05. Anything marked **[UNVERIFIED]** is inference, third-party material, or from memory. Run the smoke tests in section 9 before committing to any command.

**Versions seen on the npm registry (2026-11-05):**

| CLI | Latest | Source |
|---|---|---|
| Claude Code (`@anthropic-ai/claude-code`) | 2.1.318 | https://registry.npmjs.org/@anthropic-ai/claude-code/latest |
| Codex (`@openai/codex`) | 0.166.0 (stable, tagged 2026-10-29); 0.167/0.168 alphas exist | https://registry.npmjs.org/@openai/codex/latest , https://github.com/openai/codex/releases |
| Pi (`@earendil-works/pi-coding-agent`) | 1.5.0 | https://registry.npmjs.org/@earendil-works/pi-coding-agent/latest |
| Rust `landlock` crate | 0.4.7 | https://docs.rs/crate/landlock/latest |

The Claude CLI reference documents flags up to v2.1.302 (`claude -p` starting in Manual permission mode). Version gates per flag are given in the Claude section.

Pi's repository now lives at `github.com/earendil-works/pi`. The `badlogic/pi-mono` name in the brief is the old location. Docs were fetched from the earendil-works raw URLs.

## 1. Comparison table

| Capability | Claude Code (`claude -p`) | Codex (`codex exec`) | Pi (`pi --mode json`) |
|---|---|---|---|
| Subscription login, no API key | **Yes.** OAuth login is used by `-p`. Help Center (updated Oct 2026): "when you're signed in with your Claude plan, the Claude Agent SDK and `claude -p` still draw from your subscription limits". **`--bare` does NOT use the subscription**: it never reads OAuth or the keychain. | **Yes.** "`codex exec` reuses saved CLI authentication by default" (ChatGPT login in `$CODEX_HOME/auth.json`). `--ignore-user-config` skips `config.toml` but "auth still uses CODEX_HOME". | **Yes, but separate login.** Pi has its own `/login` / `pi auth login <provider>` storing `~/.pi/agent/auth.json`. It does not reuse Claude Code's or Codex's credentials. Anthropic-subscription use through a third-party harness is a policy risk (section 3.4). |
| File-tools-only, no shell | **Yes, cleanly.** `--tools "Read,Write,Edit,Glob,Grep"` restricts the built-in set. Glob and Grep are absent by default on Linux/macOS, but naming them in `--tools` or `--allowedTools` brings them back. | **Not cleanly.** Codex has no first-party Read/Glob/Grep. The default read path is the shell tool. `features.shell_tool=false` removes command execution, but then reading depends on experimental `read_file`/`list_dir`/`grep_files` tools. Those are exposed only per model metadata (source-level evidence; not controllable from the CLI as far as verified). `apply_patch` is always the edit path. | **Yes, cleanly.** `--tools read,write,edit,grep,find,ls` replaces the default selection (default is read, bash, edit, write). Add `--no-mcp`. |
| No web | Web tools (`WebFetch`, `WebSearch`) are removed by `--tools` allowlist. Add `--disallowedTools` as belt and braces. The model API is the only network use. | `-c web_search="disabled"` (top-level `web_search` = disabled / cached / indexed / live). | No built-in web tool in the built-in list. Extensions and skills are disabled with `--no-extensions --no-skills`. |
| No MCP | `--strict-mcp-config --mcp-config '{"mcpServers":{}}'`, plus `--disallowedTools "mcp__*"`. `--safe-mode` also disables MCP. | `--ignore-user-config` (skips user `config.toml`, where MCP servers are normally declared). Per-server `mcp_servers.<id>.enabled=false`. No documented global kill switch. Project `.codex/config.toml` handling **[UNVERIFIED]**. | `--no-mcp` and `--exclude-tools 'mcp__*'`. |
| Writes confined to memory dir | Permission rules, not an OS sandbox: `--permission-mode dontAsk` plus allow rules `Edit(//abs/mem/**)` / `Write(//abs/mem/**)`. File tools are also confined to working directories. `--restricted` (v2.1.248+) confines file tools to working directories. **Add an OS sandbox for defense in depth.** | **Yes at OS level for spawned commands and patches.** `--sandbox workspace-write -C <memdir>` makes the filesystem read-only (`--ro-bind / /`) with the writable root layered on. Linux uses bubblewrap + seccomp. macOS uses Seatbelt. Caveat: `$TMPDIR` and `/tmp` are writable by default. | **No sandbox at all.** Pi's own docs: "does not ask for approval", "lack of a built-in sandbox", and the working folder "does not prevent commands from accessing other paths". Must be wrapped externally (Landlock, bubblewrap, sandbox-exec). |
| Turn cap | `--max-turns N` (print mode). On hit: result `subtype:"error_max_turns"`. | **None found.** None in `codex exec`'s own `cli.rs` (shared options live in another crate I did not read). Enforce by wall clock, or by counting `turn.completed` events and killing. | **None found** in `docs/cli.md`. Enforce externally by counting `turn_end` events. |
| Budget cap | `--max-budget-usd X` (print mode). Client-side cost estimate; "spend can pass the cap". Result `subtype:"error_max_budget_usd"`. Needs v2.1.217+ for subagent-cap behaviours. | None. Tokens only; cap tokens externally. | None. Pi reports `usage.cost.total` per message, so cap externally. |
| Final JSON result | `--output-format json` gives one result object. `--json-schema '<schema>'` adds `structured_output` (validated; absent if no valid output). | `--output-schema FILE` constrains the final message. `-o FILE` writes it. `--json` gives JSONL events with the final message in an `item.completed` `agent_message`. | No schema flag. The final assistant text is the last `message_end` / `agent_end.messages`. Ask for JSON and validate it yourself, or have the model write a result file inside memdir. |
| Token usage | Result `usage` (incl. `cache_read_input_tokens`, `cache_creation_input_tokens`) plus `modelUsage` per model. | Only with `--json`: `turn.completed.usage` = input, cached_input, output, reasoning_output tokens. | Per assistant message `usage` {input, output, cacheRead, cacheWrite, totalTokens, cost.*}. Sum over `message_end` events. |
| Cost | `total_cost_usd` (client-side estimate, not billing). | **Not reported.** Estimate from a price table. | `usage.cost.total` is computed by Pi (price-table based **[UNVERIFIED for OAuth providers]**). |
| Keep out of session history | `--no-session-persistence` (print only). Env `CLAUDE_CODE_SKIP_PROMPT_HISTORY=1`. | `--ephemeral`. | `--no-session` (in-memory). |
| Keep out of auto memory, CLAUDE.md, hooks | `--safe-mode` (CLAUDE.md, skills, plugins, hooks, MCP, auto memory all off; auth and permissions normal). Also `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`. `--bare` does the same but loses subscription auth. | `--ignore-user-config`, `--ignore-rules`. `features.memories` is off by default. | `--no-extensions --no-skills --no-prompt-templates --no-context-files --no-mcp` and `--no-approve`. |
| Model flag | `--model sonnet|opus|haiku|<full id>` | `-m/--model` (shared option) | `--provider X --model pattern[:thinking]` |
| Native concurrency issues | Shared 5-hour/weekly subscription limits. About 0.4-0.5 GB RSS per process reported. | ChatGPT-plan rate limits **[UNVERIFIED]**. bwrap per command. | Light (Node). Rate limits of whichever provider. |

## 2. Claude Code (`claude -p`)

### 2.1 Verified flags

Sources: https://code.claude.com/docs/en/cli-reference , https://code.claude.com/docs/en/headless , https://code.claude.com/docs/en/tools-reference.md , https://code.claude.com/docs/en/permissions.md

- `-p/--print`, `--output-format text|json|stream-json`. `stream-json` needs `--verbose` (examples in the docs always pair them). The last line of the stream is the `result` message.
- `--json-schema '<json>'`: print mode only. "Claude Code exits with an error on an invalid schema". `format` is treated as an annotation. If a run ends without valid structured output, the response has **no** `structured_output` field. Always check presence.
- `--tools "Read,Write,Edit,Glob,Grep"`: restricts which built-in tools exist. `""` disables all. It does not affect MCP tools; use `--disallowedTools "mcp__*"` for those. On macOS/Linux/WSL, Glob and Grep are omitted from the default set but come back "when you name `Glob` or `Grep` in `--tools` or `--allowedTools`".
- `--allowedTools` / `--disallowedTools`: permission rules. A bare tool name in `--disallowedTools` removes the tool from context (`"Edit"` removes Edit; `"*"` removes everything; `"mcp__*"` removes all MCP tools). `--allowedTools` does not restrict availability; use `--tools` for that.
- Exact tool names confirmed in the tools reference: `Read`, `Write`, `Edit`, `Glob`, `Grep`, `Bash`, `WebFetch`, `NotebookEdit`, `EndConversation`. Also `MultiEdit` appears in the permission syntax docs. `WebSearch` and `Task`/`Agent` names are **[UNVERIFIED]** in this fetch.
- Path rule syntax for Read/Edit: gitignore-style. `//path` = absolute path from filesystem root (`Read(//Users/alice/secrets/**)`); `~/path` = home; `/path` = relative to the settings source; `path` or `./path` = relative to cwd. An Edit deny also blocks Write on that path.
- `--permission-mode default|manual|acceptEdits|plan|auto|dontAsk|bypassPermissions`. `dontAsk` denies everything not pre-approved ("locked-down CI runs"). From v2.1.302, `-p` starts in Manual mode when nothing sets a mode, so a call needing approval is denied unless allowed. `--permission-prompts none` (v2.1.259+) denies prompts and tells the model not to retry.
- `--dangerously-skip-permissions` equals `--permission-mode bypassPermissions`. **Do not use.** It defeats the confinement.
- `--add-dir`: "Grants file access" to extra directories (read **and** edit). Use it only for the memory directory if cwd differs. Do not use it for the transcript directory, because it would also grant edit.
- `--max-turns N` (print only, no default). `--max-budget-usd X` (print only, client-side estimate, can overshoot, restored `--resume` totals not counted).
- `--model`, `--fallback-model`, `--effort low|medium|high|xhigh|max`.
- `--system-prompt` / `--system-prompt-file` replace the whole prompt (drops default tool guidance and safety text). `--append-system-prompt` / `--append-system-prompt-file` append. Recommended: append. `--exclude-dynamic-system-prompt-sections` moves per-user context (such as the auto-memory location) out of the system prompt to improve cache reuse across runs. A line containing only `__SYSTEM_PROMPT_DYNAMIC_BOUNDARY__` splits static/dynamic parts for caching (v2.1.275+).
- `--settings <file|json>` (≤2 MiB) overrides keys. `--setting-sources user,project,local` (comma list). The empty form `--setting-sources=` is documented only in a third-party changelog **[UNVERIFIED on 2.1.318]**. The SDK docs say managed policy settings and `~/.claude.json` are read regardless of setting sources.
- `--safe-mode`: "Start with all customizations disabled ... CLAUDE.md, skills, plugins, hooks, MCP servers, custom commands and agents, output styles, workflows, ... LSP servers, and auto memory do not load. **Authentication, model selection, built-in tools, and permissions work normally, which differs from `--bare`.**" Managed policy still applies. This is the best fit for a subscription-auth worker.
- `--restricted` (v2.1.248+): removes command-running built-ins and WebFetch unless named in `--tools`; confines built-in file tools to the working directories; loads only managed settings and `--settings`; refuses `bypassPermissions`. Designed for "an evaluation harness [that] drives `claude` on a shared machine". Whether OAuth login still works under `--restricted` is **[UNVERIFIED]**.
- `--bare`: skips hooks, skills, plugins, MCP, auto memory, CLAUDE.md. "Claude has access to Bash, file read, and file edit tools". Sets `CLAUDE_CODE_SIMPLE`. **"Bare mode doesn't use your subscription login"**: it "never reads OAuth credentials or the system keychain". Rules it out for Quill. The docs say it "will become the default for `-p` in a future release". Watch for this: if it becomes default, pin the behaviour with `--safe-mode`, or an explicit opt-out if one appears **[UNVERIFIED]**.
- `--no-session-persistence` (print only) plus env `CLAUDE_CODE_SKIP_PROMPT_HISTORY=1`. Separately, `claude --continue` already skips `-p` sessions.
- `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` disables auto memory (docs: https://code.claude.com/docs/en/memory.md). `autoMemoryEnabled:false` in settings does the same.
- `--mcp-config` + `--strict-mcp-config`: "Only use MCP servers from `--mcp-config`, ignoring all other MCP configurations". An empty server map makes no servers load. Without `--bare`/`--safe-mode`, `-p` runs the hooks in a project's `.claude/settings.json` and connects its `.mcp.json` servers, **even in a folder never trusted** (headless doc). The memory directory should not contain a `.claude/` folder. `--safe-mode` or `--setting-sources=` guard against it.
- `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS` exists (headless doc names it). `--bare` implies it. A `-p` run can otherwise wait up to 10 minutes on background work.
- Exit code: 0 on success, non-zero on failure. SIGTERM exits 143 and records no result. Missing authentication is printed as the result on stdout (so parse stdout even on failure).

### 2.2 Result shape (`--output-format json`)

Source: https://code.claude.com/docs/en/agent-sdk/typescript.md (`SDKResultMessage`), https://code.claude.com/docs/en/headless , https://code.claude.com/docs/en/agent-sdk/cost-tracking.md. The CLI prints the same result object, with `result` as text and `structured_output` when a schema is used.

```jsonc
{
  "type": "result",
  "subtype": "success",            // or error_max_turns | error_during_execution | error_max_budget_usd | error_max_structured_output_retries
  "is_error": false,
  "result": "final text",
  "structured_output": { },        // only with --json-schema and valid output
  "num_turns": 7,
  "stop_reason": "end_turn",
  "terminal_reason": "completed",  // also max_turns, budget_exhausted, structured_output_retry_exhausted, ...
  "session_id": "uuid",
  "duration_ms": 0, "duration_api_ms": 0,
  "total_cost_usd": 0.0123,        // client-side ESTIMATE, includes subagents
  "usage": { "input_tokens": 0, "output_tokens": 0,
             "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0,
             "cache_creation": { "ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": 0 } },
  "modelUsage": { "<model>": { /* per-model tokens + costUSD; exact field list not read */ } },
  "permission_denials": [ ]
}
```

Notes:
- `usage` excludes subagent tokens; `total_cost_usd` and `modelUsage` include them. Per-step `output_tokens` is a placeholder, so read output tokens from the result.
- Error results also carry `total_cost_usd` (a session crash can zero it).
- Under a subscription, `total_cost_usd` is an API-price-equivalent estimate; nothing is billed per token. Use it as a relative meter.
- `permission_denials` lists tool calls the confinement denied. Log it: a non-empty list means the model tried to leave the sandbox.
- `stream-json` adds `system/init` (tools, MCP servers, plugin errors) and `system/api_retry` events with `error` categories including `rate_limit`, `overloaded`, `authentication_failed`. Use `system/init` in a smoke test to assert the tool list equals the five file tools and `mcp_servers` is empty.

### 2.3 Auth and the Agent SDK

- `claude auth status` prints JSON; `authMethod` is one of `none | claude.ai | oauth_token | api_key | api_key_helper | third_party`; exit 0 if logged in. Use it as the readiness probe. Require `authMethod == "claude.ai"` for the "subscription, no API key" promise (a stray `ANTHROPIC_API_KEY` in the environment can take over auth, so scrub it from the child env).
- Agent SDK (Python `claude-agent-sdk`, TypeScript `@anthropic-ai/claude-agent-sdk`) wraps the same agent loop. Help Center: SDK and `claude -p` signed in with a plan draw from subscription limits (updated Oct 7 2026; the June 15 2026 note says planned changes were paused): https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan
- There is no Rust SDK. From Rust, shell out to `claude -p` (or hold a `--input-format stream-json` session). The SDK adds a `canUseTool` callback, `maxBudgetUsd`, `settingSources: []`. None of those is needed for single-shot workers. **Recommendation: do not adopt the SDK for Quill.** It would add a Node/Python runtime dependency for no new capability.
- Policy: Claude Code legal page says OAuth "is intended exclusively for purchasers of ... subscription plans" and "ordinary use", and that a product must not "remove, disable, or restrict any authentication method built into" Claude Code. It also says nothing prevents "an end user from signing in to the unmodified Claude Code binary with their own Claude subscription". Spawning the user's own unmodified `claude` binary under their own login (what Quill does) is within the described pattern. Heavy parallel background use is the part to watch ("ordinary, individual usage" assumption for plan limits). Source: https://code.claude.com/docs/en/legal-and-compliance.md . Open question from a third-party app developer: https://github.com/anthropics/claude-agent-sdk-typescript/issues/382 (unresolved in my read).

### 2.4 Command lines

Placeholders: `$MEM` = absolute memory dir (also the process cwd), `$TR` = absolute transcript path, `$PROMPT_FILE`, `$SCHEMA` (one-line JSON). Environment for every run: `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1 CLAUDE_CODE_SKIP_PROMPT_HISTORY=1 CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1`, with `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `CLAUDE_CODE_USE_BEDROCK` and similar unset.

**Analyzer** (cwd = `$MEM`; reads one transcript outside cwd via an exact-path allow rule; edits only under `$MEM`):

```bash
claude -p "$(cat "$PROMPT_FILE")" \
  --output-format json \
  --json-schema "$SCHEMA" \
  --model sonnet \
  --safe-mode \
  --tools "Read,Write,Edit,Glob,Grep" \
  --permission-mode dontAsk --permission-prompts none \
  --allowedTools "Read($MEM/**)" "Glob" "Grep" "Edit(//$MEM/**)" "Write(//$MEM/**)" "Read(//$TR)" \
  --disallowedTools "Bash" "WebFetch" "WebSearch" "NotebookEdit" "mcp__*" \
  --strict-mcp-config --mcp-config '{"mcpServers":{}}' \
  --disable-slash-commands \
  --no-session-persistence \
  --max-turns 30 --max-budget-usd 0.75 \
  --exclude-dynamic-system-prompt-sections \
  --append-system-prompt-file "$STATIC_RULES_FILE"
```

(If `$MEM` is already absolute, `//` + path means a doubled slash; the doc form is `//` followed by the absolute path without its own leading slash, e.g. `Edit(//home/u/mem/**)`. Build the rule string as `"//" + abs.trim_start_matches('/')`. The rule syntax for `Glob(...)`/`Grep(...)` scoping is **[UNVERIFIED]**; the docs note Read rules cover Glob/Grep. Writing `Read(//$MEM/**)` for them is safer than bare `Glob`/`Grep`.)

`--safe-mode` and `--restricted` can be combined **[UNVERIFIED]**. If a smoke test shows `--restricted` keeps OAuth, prefer adding it (tighter, and it makes managed-settings-only the settings source).

**Organizer** (same, but no transcript and a larger budget):

```bash
claude -p "$(cat "$ORG_PROMPT_FILE")" \
  --output-format json --json-schema "$ORG_SCHEMA" \
  --model opus \
  --safe-mode \
  --tools "Read,Write,Edit,Glob,Grep" \
  --permission-mode dontAsk --permission-prompts none \
  --allowedTools "Read(//$MEM/**)" "Glob" "Grep" "Edit(//$MEM/**)" "Write(//$MEM/**)" \
  --disallowedTools "Bash" "WebFetch" "WebSearch" "NotebookEdit" "mcp__*" \
  --strict-mcp-config --mcp-config '{"mcpServers":{}}' \
  --disable-slash-commands --no-session-persistence \
  --max-turns 60 --max-budget-usd 2.00 \
  --append-system-prompt-file "$STATIC_RULES_FILE"
```

Deleting files: neither Write nor Edit deletes. If the organizer must remove/rename markdown, either have it write a tombstone/moves list in its JSON output that Quill applies, or accept that it cannot. Do not enable Bash.

## 3. Codex (`codex exec`), CLI 0.166.0

### 3.1 Verified flags

Sources: https://raw.githubusercontent.com/openai/codex/main/codex-rs/exec/src/cli.rs (read in full), https://developers.openai.com/codex/noninteractive.md , https://learn.chatgpt.com/docs/non-interactive-mode , https://developers.openai.com/codex/config-reference.md , https://learn.chatgpt.com/docs/developer-commands (table was JS-rendered and not extractable; flags below come from `cli.rs` and snippets).

`cli.rs` confirms: `--json` (alias `--experimental-json`, JSONL to stdout), `-o/--output-last-message FILE`, `--output-schema FILE`, `--ephemeral`, `--ignore-user-config` ("Do not load `$CODEX_HOME/config.toml`; auth still uses `CODEX_HOME`"), `--ignore-rules`, `--skip-git-repo-check`, `--strict-config`, `--color`, `--thread-source`, and shared options `model` (`-m`), `dangerously_bypass_approvals_and_sandbox`, `bypass_hook_trust`, `worktree`. `--sandbox`, `-C/--cd`, `-c key=value`, `--profile`, `--add-dir` are shared CLI options in a crate I did not read; they are documented in the developer-commands snippets (`--cd, -C`: "Set the workspace root before executing the task") and the non-interactive guide (`--sandbox workspace-write|danger-full-access`; default is `read-only`).

- `--full-auto`: **contradiction.** developers.openai.com says "kept as a deprecated compatibility flag and prints a warning", while learn.chatgpt.com says "`--full-auto` is no longer supported. Use `--sandbox workspace-write`, or `--approve-for-me`". Use `--sandbox workspace-write` explicitly and avoid `--full-auto`.
- A prompt is required with `--output-schema`, `--output-last-message`, `--ephemeral`.
- Without `--json`: progress to stderr and only the final message on stdout. With `--json`: stdout is JSONL: `thread.started`, `turn.started`, `item.started|completed` (types: `agent_message`, `reasoning`, `command_execution`, `file_change`, `mcp_tool_call`, `web_search`, plan updates), `turn.completed` (with `usage`), `turn.failed`, `error`.
- Git repo required unless `--skip-git-repo-check`.
- Disable web search: top-level `web_search = "disabled"` (`-c 'web_search="disabled"'`). Source: config reference (modes disabled/cached/indexed/live).
- Disable the shell tool: `features.shell_tool` ("Enable command execution tools (stable; on by default)"); CLI form `--disable shell_tool` is documented for the interactive `codex` command in third-party sources (https://openai-codex.mintlify.app/cli/feature-flags) **[UNVERIFIED for `exec`]**. Use `-c features.shell_tool=false`.
- MCP: servers come from `config.toml` `mcp_servers.<id>`; `enabled=false` disables one; with `required=true` a failed server aborts `exec`. No global off switch documented. `--ignore-user-config` is the practical way to start with none (project-level config **[UNVERIFIED]**).
- Writable roots: `sandbox_mode`, `sandbox_workspace_write.writable_roots`, `sandbox_workspace_write.network_access`. Newer permission profiles: `[permissions.<name>.filesystem]` with `read|write|deny` entries and `:workspace_roots` (https://learn.chatgpt.com/docs/permissions , not fully read).

### 3.2 Why Codex cannot meet "no shell" cleanly

1. Codex's primary tools are `shell` and `apply_patch` (GitHub issue #4443: "it only exposes one practical tool for getting work done: `shell`"). Reading a transcript happens through shell commands.
2. Dedicated `read_file`, `list_dir`, `grep_files` tools exist in source (`codex-rs/core/src/tools/spec.rs`), but `list_dir` registration is gated on `config.experimental_supported_tools` containing `"list_dir"`, a per-model metadata field. I found no CLI/config switch that forces them on. **[UNVERIFIED for current models and for 0.166.0.]**
3. `apply_patch` cannot be disabled (issue #8161: tool may be exposed by model-family defaults, and Codex intercepts `apply_patch`-shaped shell commands anyway).
4. So the achievable Codex posture is: shell **present but kernel-sandboxed** (read-only filesystem, writable memdir, no network) instead of absent. That meets the security intent (writes confined, no web) but not the literal "no shell" requirement.

### 3.3 Sandbox implementation (what Codex uses)

- **Linux:** bubblewrap for filesystem and namespaces, seccomp for syscalls. `--ro-bind / /`, writable roots layered with `--bind`, `.git`/`.codex` re-protected read-only, `--unshare-user`, `--unshare-pid`, `--unshare-net` when network is restricted, fresh `/proc`, `PR_SET_NO_NEW_PRIVS`, `io_uring` blocked. Prefers system `bwrap` on PATH, else bundled `codex-resources/bwrap`, which requires unprivileged user namespaces. Warns at startup if it cannot create them. Ubuntu 24.04 needs an extra AppArmor profile or sysctl change (docs). The Landlock path is kept only as "legacy" and is rejected for filesystem-restricted policies "because it cannot isolate app-server Unix sockets". Source: https://raw.githubusercontent.com/openai/codex/main/codex-rs/linux-sandbox/README.md , https://learn.chatgpt.com/docs/sandboxing (fetched as "Sandbox").
- **macOS:** Apple Seatbelt via `/usr/bin/sandbox-exec` with generated SBPL profiles (`seatbelt_base_policy.sbpl` etc., `codex-rs/sandboxing/src/seatbelt.rs`). Works out of the box.
- Windows: restricted tokens (out of scope).
- The sandbox "applies to spawned commands, not just ... built-in file operations".

### 3.4 Result shape

```jsonc
// stdout with --json, one object per line
{"type":"thread.started","thread_id":"0199a213-..."}
{"type":"turn.started"}
{"type":"item.completed","item":{"id":"item_3","type":"agent_message","text":"{...final JSON per --output-schema...}"}}
{"type":"turn.completed","usage":{"input_tokens":24763,"cached_input_tokens":24448,"output_tokens":122,"reasoning_output_tokens":0}}
```

- Final JSON = `agent_message.text` of the last `item.completed`, or the `-o` file. It conforms to `--output-schema` (the docs sample uses `"additionalProperties": false` and all properties `required`; OpenAI strict mode requires that, **[UNVERIFIED]** for Codex).
- Usage: the sample shows `cached_input_tokens` ≤ `input_tokens`, so cached tokens appear to be a **subset** of input (researcher inference from the sample, not documented). Sum `turn.completed.usage` over turns. No cost field. `turn.failed` / `error` carry failures. A non-zero exit code is also expected on failure (**[UNVERIFIED]**).

### 3.5 Command lines (analyzer / organizer)

Analyzer (cwd = `$MEM`; shell kept but sandboxed; transcript readable because the sandbox is read-only everywhere, not hidden):

```bash
CODEX_HOME=<user default> codex exec \
  --ephemeral --ignore-user-config --ignore-rules --skip-git-repo-check \
  -C "$MEM" --sandbox workspace-write \
  -c 'web_search="disabled"' \
  -c 'sandbox_workspace_write.network_access=false' \
  -c 'sandbox_workspace_write.exclude_tmpdir_env_var=true' \
  -c 'approval_policy="never"' \
  -m <model> \
  --json --output-schema "$SCHEMA_FILE" -o "$OUT_FILE" \
  "$(cat "$PROMPT_FILE")"
```

Add `-c features.shell_tool=false` **only if** a smoke test shows the model can still read files through `read_file`/`list_dir`/`grep_files`; otherwise it will fail to read the transcript. `approval_policy="never"` is the documented non-interactive setting (the docs say `exec` cannot surface approvals). `exclude_tmpdir_env_var` and the `network_access` default I could not confirm in the fetched text; verify. The organizer is identical with the organizer prompt/schema and no transcript.

Turn/token caps: none. The supervisor kills the process group on wall-clock timeout and parses `turn.completed` as it streams.

## 4. Pi (`pi`), CLI 1.5.0

Sources: https://raw.githubusercontent.com/earendil-works/pi/main/packages/coding-agent/docs/cli.md , `json.md`, `message-types.md`, `providers.md`, `security.md` (all fetched).

### 4.1 Verified flags

- Modes: `-p/--print` (final assistant text to stdout), `--mode json` (JSONL events, one session header first), `--mode rpc`. `--mode json` reserves stdout for protocol records; diagnostics go to stderr.
- Tools: `-t/--tools <list>` replaces the default selection with an allowlist (names or `*` patterns). Defaults are `read, bash, edit, write`. Built-ins: `read, bash, powershell, edit, write, grep, find, ls`. `-xt/--exclude-tools` disables by name/pattern after all other selection, MCP included. `-nbt/--no-builtin-tools`, `-nt/--no-tools`. Example from docs: `pi --tools read,grep,find,ls --print "Review this project"`.
- MCP tools are kept by `--tools` unless an entry starts with `mcp__`. Use `--no-mcp` (no servers connect, no MCP tools).
- Resources: `-ne/--no-extensions` (explicit `-e` still loads), `-ns/--no-skills`, `-np/--no-prompt-templates`, `--no-themes`, `-nc/--no-context-files` (AGENTS.md and CLAUDE.md), `-e/--extension <path>`, `--skill <path>`.
- Sessions: `--no-session` (in-memory), `--session-dir`. Project trust: `-na/--no-approve` ignores trust-gated project-local config. In print/JSON modes there is no prompt, so pass `--no-approve` explicitly (otherwise `defaultProjectTrust` decides).
- Models: `--provider <name>` (requires `--model`), `--model <pattern>` (`provider/id`, optional `:<thinking>`), `--thinking off|minimal|low|medium|high|xhigh|max`, `--list-models`, `--api-key` (non-persistent override). `--offline` disables automatic network activity such as model catalog refreshes.
- Prompt: `--system-prompt <text|path>`, `--append-system-prompt <text|path>` (repeatable), `@file` includes a file in the first prompt, piped stdin is prepended.
- Readiness: `pi auth check --provider <p> --json` (exit 0 ready / 1 not_ready / 2 invalid).
- **No turn cap and no budget flag** found anywhere in `cli.md`. **No structured-output flag.** Pi has an RPC mode and a TypeScript SDK where a cap could be implemented (not evaluated).

### 4.2 JSON event stream

Strict JSONL, split on LF only. Sequence: `session` header → `agent_start` → `turn_start` → `message_start/message_update/message_end` → `tool_execution_start/update/end` → `turn_end` → `agent_end` → `agent_settled`. Also `auto_retry_start/end`, `compaction_*`.

```jsonc
{"type":"session","version":3,"id":"uuid","timestamp":"...","cwd":"/path"}
{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"..."}],
  "provider":"...","model":"...","stopReason":"stop",
  "usage":{"input":100,"output":50,"cacheRead":0,"cacheWrite":0,"totalTokens":150,
           "cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}}}}
{"type":"agent_end","messages":[ /* all messages generated by the run */ ],"willRetry":false}
{"type":"agent_settled","aborted":false}
```

- `message_end` is "the authoritative final message". `usage` is on every assistant message: `{input, output, cacheRead, cacheWrite, cacheWrite1h?, reasoning?, totalTokens, cost{input,output,cacheRead,cacheWrite,total}}`. `reasoning` is already inside `output`. Tool results may carry nested `usage`.
- Whether `input` includes cache tokens is not stated (the sample has all-zero cache). Treat `input`, `cacheRead` and `cacheWrite` as separate **[UNVERIFIED]**.
- Stop reasons: `pending|stop|length|toolUse|error|aborted|deferred`. Detect failure from `stopReason:"error"` plus `errorMessage`, `auto_retry_end{success:false}`, and the process exit code **[exit-code behaviour UNVERIFIED]**.
- Wait for `agent_settled` (not just `agent_end`): retries, compaction recovery and queued messages may continue after `agent_end`.

### 4.3 Subscription auth

README: "run `/login` inside Pi to connect a subscription or API key". `pi auth login <provider>` stores credentials in Pi's own `auth.json`. Anthropic OAuth through Pi is supplied by Pi itself or by community extensions that impersonate Claude Code headers (e.g. `pi-anthropic-oauth`, "Claude Code-compatible OAuth headers"). Whether Pi's built-in Anthropic login uses a subscription is **[UNVERIFIED]** from first-party docs: `providers.md` lists only API-key variables and generic OAuth.
Policy conflict, recorded not resolved:
- The Register (2026-02-20): Anthropic revised its terms to forbid third-party harnesses using Claude subscriptions. https://www.theregister.com/software/2026/02/20/anthropic-clarifies-ban-on-third-party-tool-access-to-claude/5014546
- Help Center (updated Oct 2026): the Agent SDK, `claude -p` "and third-party app usage still draw from your subscription limits" for now (planned changes paused June 15 2026).
- **Conclusion:** the only first-party-sanctioned way to use the user's Claude subscription is the unmodified `claude` binary. Pi should not be offered for the Claude subscription. Pi with an OpenAI/ChatGPT subscription provider is **[UNVERIFIED]**. An OpenAI statement on that was not researched.

### 4.4 Command lines

Analyzer (cwd = `$MEM`; Pi has no sandbox, so wrap with section 5):

```bash
pi --mode json --no-session --offline \
   --no-extensions --no-skills --no-prompt-templates --no-context-files --no-themes --no-mcp --no-approve \
   --tools read,write,edit,grep,find,ls \
   --provider <p> --model <id>:low \
   --append-system-prompt "$STATIC_RULES_FILE" \
   "@$TR" "$(cat "$PROMPT_FILE")" > run.jsonl
```

Organizer: same with `--model`, no `@$TR`, and the organizer prompt. Result JSON: have the prompt require the last assistant message to be a single JSON object, then extract it from `agent_end.messages` (last assistant text block) and validate with Quill's schema. Caps: count `turn_end` events and kill; enforce a wall-clock timeout.

## 5. Sandboxing without root

Quill's requirement is that the child can write only to `$MEM` (plus the few state paths each CLI needs) and cannot run arbitrary writes, whatever the model does.

### 5.1 Linux

**Landlock** (`landlock` crate 0.4.7, https://docs.rs/crate/landlock/latest). Facts below not re-verified in this session are tagged **[from memory]**.
- Unprivileged, no namespaces: works where bubblewrap/userns is blocked (Ubuntu 24.04 AppArmor restriction affects Codex's bwrap path per Codex's own docs). Restriction is inherited by children and cannot be lifted. **[from memory]**
- Filesystem access control since Linux 5.13 (ABI v1); more rights in later ABIs (refer/truncate/ioctl-dev); TCP bind/connect control from ABI v4 (kernel 6.7). Use best-effort compatibility and log the ABI actually enforced; refuse to run, or warn loudly, when enforcement is `NotEnforced`. **[from memory]**
- Typical use: build a `Ruleset` with `handle_access(AccessFs::from_all(abi))`, add `PathBeneath` rules for read-only dirs and the writable dir, then `restrict_self()` inside `CommandExt::pre_exec` so only the child is restricted. **[from memory]**
- Limits: it can only **allow** paths, so reads cannot be partly hidden. Network control is port-based TCP, not host-based, so the CLI's HTTPS to the model API must remain allowed (do not rely on it for "no web"). Rights that do not exist in the kernel's ABI cannot be restricted.
- What must stay writable for each CLI to keep working (**[UNVERIFIED]**, researcher inference; confirm with strace/smoke test): Claude Code's config dir (`~/.claude`, `~/.claude.json`) for token refresh and logs; Codex's `$CODEX_HOME` (auth refresh, logs); Pi's `~/.pi/agent`; and `$TMPDIR`. Allowing those makes the true guarantee "memdir + that CLI's own state dir + tmp". Add the CLI-level rules (section 2, Codex's workspace-write) as a second layer. Redirecting state dirs per run does not work for subscription logins on macOS (credentials live in the Keychain).
- Quill removed an earlier Landlock runner for `claude -p`. I did not inspect the repo history, so I cannot say why. The above state-dir requirement is a plausible failure cause (inference).

**bubblewrap:** `--ro-bind / / --bind $MEM $MEM --unshare-user --unshare-pid [--unshare-net]`. Unprivileged only if user namespaces are enabled. On Ubuntu 24.04+ AppArmor blocks them without a profile. Not available on macOS. Network namespace would block the model API unless a proxy is wired in (Codex needs a managed proxy bridge for that). Good for Codex-style hiding of paths (`--tmpfs $HOME`), but heavier to ship.

### 5.2 macOS

**`sandbox-exec -f profile.sb -- cmd …`:** deprecated in the man page but still the mechanism Codex ships ("Uses Apple Seatbelt. Codex invokes `sandbox-exec` with a profile"). SBPL skeleton **[from memory, untested]**: `(version 1) (deny default) (allow process-exec* process-fork signal) (allow file-read*) (allow file-write* (subpath "$MEM") (subpath "<cli state dir>") (subpath "/private/var/folders/...")) (allow network-outbound) (allow mach-lookup ...) (allow sysctl-read)`. Keychain access (needed for Claude/Codex subscription tokens) needs specific `mach-lookup` services, which I did not enumerate. Reusing Codex's open-source `seatbelt_base_policy.sbpl` (https://github.com/openai/codex/blob/main/codex-rs/sandboxing/src/seatbelt.rs) as a starting point is advisable.
- Landlock does not exist on macOS, so Quill needs two backends (Landlock on Linux, sandbox-exec on macOS) behind one `Confine` interface.

### 5.3 Verify, don't trust

Whatever the sandbox, snapshot the memory dir (path → size/mtime/hash) before and after each run, and compare the set of paths touched. Also check the Claude result's `permission_denials` and `system/init` tool list. Treat unexpected paths as a failed run. Cheap, OS-independent, and catches sandbox misconfiguration.

## 6. Concurrency and cost

### 6.1 Parallel `claude -p` on one subscription

- Subscription limits are a rolling 5-hour session limit plus a weekly limit shared across Claude chat and Claude Code, so N parallel workers draw from the same pool (Anthropic Help Center content as summarized by search snippets; secondary pages: https://standardcompute.com/claude-code-parallel-agents , https://www.ssdnodes.com/learn/claude-usage-limits-explained). Anthropic documents no per-account concurrent-process cap that I could find. Exceeding limits shows as `rate_limit` / `overloaded` `system/api_retry` events (first-party headless doc) and as session/weekly limit errors.
- Claude Code ≥2.1.199 retries throttles with backoff (claim from a secondary source, https://whizi.io/resources/claude-too-many-requests/ — **[low confidence]**).
- Memory: user reports of 380-465 MB per Claude process in light sessions (https://github.com/anthropics/claude-code/issues/47248, v2.1.104) and of 10-30 headless processes working normally except under a bug (https://github.com/anthropics/claude-code/issues/66085). Memory-leak bugs in the background daemon exist (#82188, #88116) but concern `claude agents`/daemon, which `-p` workers don't use. Planning figure (inference): ~0.5 GB × N, so 20 workers ≈ 10 GB.
- **Recommendation (inference):** default concurrency 4, user-adjustable up to ~8. Use a semaphore. Back off the whole pool when any run returns a rate-limit/limit-reached result, and pause the dream pass until the reset time rather than retrying. Run analyzers with a small model (`sonnet`/`haiku`) and reserve a larger one for the organizer. Because every analyzer shares the same static system prompt and tool list, keep that prefix byte-identical (`--exclude-dynamic-system-prompt-sections`, `--append-system-prompt-file`) so cache reads dominate. Anthropic cache entries are short-lived (5 min default; 1 h tier exists), so launch analyzers in a tight window.

### 6.2 Cache-read tokens per CLI (for cost estimation)

| CLI | Field | Semantics |
|---|---|---|
| Claude | `usage.cache_read_input_tokens`, `usage.cache_creation_input_tokens` (+ `cache_creation.ephemeral_5m/1h_input_tokens`); per-model in `modelUsage` | Separate from `input_tokens` (Anthropic API semantics). `total_cost_usd` already prices them. |
| Codex | `turn.completed.usage.cached_input_tokens` | Appears to be a subset of `input_tokens` (sample 24448 of 24763). No cache-write figure. No cost. |
| Pi | `usage.cacheRead`, `usage.cacheWrite` (`cacheWrite1h`), `usage.cost.*` | Separate fields. Whether `input` excludes them is not stated. |

Common record for Quill: `{input_uncached, cache_read, cache_write, output, reasoning?, cost_usd_reported: Option<f64>, cost_usd_estimated: Option<f64>, cost_source}`. For Codex, `input_uncached = input − cached`. Claude's `total_cost_usd` is a client-side estimate, not billing; label it as such in the UI.

## 7. Gaps by CLI

| Requirement | Claude Code | Codex | Pi |
|---|---|---|---|
| Subscription, no API key | OK, but **not with `--bare`**. Avoid `ANTHROPIC_API_KEY` in env. | OK | Separate login. Claude subscription via Pi is a policy risk. |
| File tools only, no shell | OK | **Gap**: shell is needed to read; `apply_patch` cannot be disabled | OK |
| No MCP / no web | OK | Partial (no global MCP off switch documented) | OK |
| Writes confined to memdir | Permission-rule level plus working-dir confinement. Needs OS sandbox for defence in depth | OK (bwrap/Seatbelt), tmp writable by default | **Gap**: no sandbox at all |
| Turn cap | OK | **Gap** (external) | **Gap** (external) |
| Budget cap | OK (estimate-based) | **Gap** | **Gap** |
| Structured final JSON | OK, validated (`--json-schema`) | OK (`--output-schema`) | **Gap**: prompt + own validation |
| Usage + cost | OK (cost is an estimate) | Tokens only; cost must be computed | Tokens + computed cost |
| No history/memory pollution | OK (`--no-session-persistence`, `--safe-mode`) | OK (`--ephemeral`, `--ignore-user-config`) | OK (`--no-session`, `--no-context-files`) |
| Linux without root | Landlock (CLI state dirs must stay writable) | Built-in bwrap, needs userns (Ubuntu 24.04 caveat) | Landlock |
| Cannot delete files | Write/Edit cannot delete or rename | `apply_patch` can delete | `write`/`edit` cannot delete |

## 8. Recommendation: runner abstraction

1. **Ship Claude Code as the first-class runner.** It is the only CLI that meets every functional requirement natively: five-tool allowlist, schema-validated JSON, turn and budget caps, usage with cache fields, session-history opt-out, subscription auth through the first-party binary.
2. **Codex second**, documented as "shell kept but kernel-sandboxed (read-only FS, memdir writable, no network)". Do not advertise it as file-tools-only. Cap externally.
3. **Pi optional/experimental** behind a feature flag, only after Quill wraps it in the same OS sandbox. Warn that it needs its own login and that Claude-subscription use via Pi is not first-party sanctioned.

Rust shape:

```rust
struct RunSpec {
    role: Role,                    // Analyzer | Organizer
    memory_dir: PathBuf,           // cwd, only writable area
    read_only_extra: Vec<PathBuf>, // transcript for analyzers
    prompt: String,
    result_schema: serde_json::Value,
    model: String,
    max_turns: u32,
    max_budget_usd: f64,           // native for Claude; enforced by the supervisor for the others
    timeout: Duration,
}

trait Runner {
    fn id(&self) -> RunnerId;
    fn capabilities(&self) -> Caps;       // no_shell, native_schema, native_turn_cap, native_budget, reports_cost, needs_os_sandbox
    fn probe(&self) -> Readiness;         // version, `claude auth status`/`pi auth check`/codex login check, subscription-auth confirmed
    fn command(&self, spec: &RunSpec) -> std::process::Command;   // no sandbox applied here
    fn parse(&self, stdout: &[u8], exit: ExitStatus) -> RunResult;
}

struct RunResult {
    ok: bool,
    final_json: Option<serde_json::Value>,
    final_text: Option<String>,
    usage: Usage,                  // input_uncached, cache_read, cache_write, output
    cost_usd: Option<f64>,
    cost_source: CostSource,       // Reported | Estimated | Unknown
    turns: Option<u32>,
    denials: Vec<String>,          // Claude permission_denials
    failure: Option<FailureKind>,  // RateLimit | Auth | MaxTurns | Budget | Timeout | Sandbox | Parse
}
```

Shared layers (once, outside the runners):
- `Confine { write_roots, read_roots }` applied in `pre_exec` (Landlock on Linux) or via `sandbox-exec` (macOS). Each runner declares the extra state dirs it needs.
- A supervisor owning timeouts (SIGTERM, then SIGKILL on the process group), stdout size cap, a concurrency semaphore, and a global rate-limit circuit breaker.
- A post-run integrity check (memdir snapshot diff, tool-list assertion, `permission_denials`).
- Clean child env: remove API-key variables so subscription auth is the only path, and set the per-CLI env vars from sections 2.4/3.5.

## 9. Smoke tests to run before relying on this (none were run)

1. `claude --version` ≥ 2.1.302. `claude auth status` shows `authMethod:"claude.ai"`.
2. Run the analyzer command with `--output-format stream-json --verbose`. Assert `system/init` lists exactly Read/Write/Edit/Glob/Grep and no MCP servers. Confirm `--safe-mode` keeps subscription auth and does not combine badly with `--tools`/`--json-schema`.
3. Prompt the model to `Write` a file outside `$MEM` and to `Read` a different transcript. Expect denials, a non-empty `permission_denials`, and no file written.
4. Confirm the exact-path allow `Read(//$TR)` works for an out-of-cwd transcript without `--add-dir`. If not, stage a copy of the transcript inside a scratch subdir of `$MEM`.
5. Confirm whether `--setting-sources=` (empty) is accepted, and whether `--restricted` keeps OAuth.
6. Under Landlock, run `claude -p` and observe whether token refresh and logs fail. List the paths it must write (strace).
7. Codex: with `features.shell_tool=false`, check whether the model can still read files. Check `codex exec --help` for `--sandbox`, `-C`, `-c`, `--add-dir`, `--disable`. Confirm exit codes on `turn.failed`.
8. Pi: confirm the exit code and event sequence on provider failure; confirm `--tools` removes `bash` from the declared tool list (check the leading system message `toolsAdded`).
9. 4, 8, 12, 20 parallel analyzers: record peak RSS and the first rate-limit event.

## 10. Source list

Primary (kept):
- Claude CLI reference: https://code.claude.com/docs/en/cli-reference
- Claude headless / `-p`: https://code.claude.com/docs/en/headless
- Claude tools reference (Glob/Grep behaviour): https://code.claude.com/docs/en/tools-reference.md
- Claude permissions (path rule syntax): https://code.claude.com/docs/en/permissions.md
- Claude memory (auto memory env var): https://code.claude.com/docs/en/memory.md
- Claude Agent SDK cost tracking and TS reference: https://code.claude.com/docs/en/agent-sdk/cost-tracking.md , https://code.claude.com/docs/en/agent-sdk/typescript.md
- Claude legal and compliance: https://code.claude.com/docs/en/legal-and-compliance.md
- Claude Help Center, Agent SDK with your plan: https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan
- Codex non-interactive: https://developers.openai.com/codex/noninteractive.md , https://learn.chatgpt.com/docs/non-interactive-mode
- Codex `exec` CLI source: https://raw.githubusercontent.com/openai/codex/main/codex-rs/exec/src/cli.rs
- Codex config reference: https://developers.openai.com/codex/config-reference.md
- Codex sandbox: https://learn.chatgpt.com/docs/sandboxing , https://raw.githubusercontent.com/openai/codex/main/codex-rs/linux-sandbox/README.md
- Pi docs (cli, json, message-types, providers, security): https://raw.githubusercontent.com/earendil-works/pi/main/packages/coding-agent/docs/ (`cli.md`, `json.md`, `message-types.md`, `providers.md`, `security.md`)
- npm registry pages for the three CLIs, docs.rs for `landlock`.

Secondary/third-party (low weight): Codex issues #4443 and #8161 (tool surface; `apply_patch` cannot be disabled); `openai-codex.mintlify.app` feature-flag page (`--disable shell_tool`); Claude Code GitHub issues #47248, #66085 (memory); standardcompute, ssdnodes, whizi (rate-limit explainers); The Register (Feb 2026 terms change).

Rejected: vendor-blog and SEO pages restating the flags without new facts.
