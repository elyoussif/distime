# Terminal rendering

The CLI has two layers:

- components::tui owns Ratatui pages that need state, keyboard events, or a defined page mode.
- components::ui is the shared vocabulary used by one-shot commands: headers, sections, prose, rows, fields, tables, callouts, and code blocks.

## Page modes

Implement tui::Page when a view needs a lifecycle of its own:

- Static draws a page once in a small inline viewport.
- Hybrid keeps a small inline viewport alive while handling a limited set of events.
- Interactive owns the full terminal and runs a keyboard-driven event loop.

Use tui::run to host those pages. It detects whether stdin and stdout are terminals and allows callers to keep a plain-text fallback for pipes and automation.

## Shared command output

Finite, human-readable commands start ui::begin_session before dispatch and call ui::finish_session after dispatch. During that scope, each ui::* output primitive is rendered by Ratatui and inserted above a one-row inline viewport. The output therefore behaves like normal CLI output and remains in terminal scrollback.

The session is intentionally not used for long-running or prompt-driven commands. Runtime logs, status --watch, tail, login prompts, and database confirmation prompts keep their own I/O lifecycle. A command that emits JSON bypasses the session entirely.

Keep command code expressed in terms of ui::* instead of constructing Ratatui widgets inside every command. That keeps visual vocabulary and semantic theme decisions centralized. Add a tui::Page only when interaction or page-level layout is needed.

## Theme

components::theme resolves project mode and semantic color overrides once. The Ratatui renderer maps those semantic colors onto widget styles. The existing Miette report handler continues to own diagnostic source spans and stderr formatting; it uses the same semantic palette.

## Tests

Test page rendering with Ratatui's TestBackend and ui text transformations independently of a live terminal. Never add terminal initialization to unit tests.
