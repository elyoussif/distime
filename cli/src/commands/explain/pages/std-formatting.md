# Formatting helpers

Formatting helpers produce strings for Discord messages and views. They do not replace validation or message policy.

## Mentions and channels

- fmt::user(id) returns a Discord user mention.
- fmt::role(id) returns a role mention.
- fmt::channel(id) returns a channel mention.

Creating a mention string does not guarantee it will notify anyone. Distime suppresses mention parsing for outbound messages by default unless the message payload explicitly declares an allowed_mentions policy.

## Timestamps

fmt::time(at, style) formats a Discord timestamp token. The supported styles are t, T, d, D, f, F, and R; the default is f.

## Text helpers

- escape(text) escapes common Markdown-sensitive characters before interpolation. It is not an HTML sanitizer and does not suppress Discord mentions.
- code(text, lang) wraps text in a fenced code block and neutralizes embedded triple-backtick sequences.
- truncate(text, max) cuts a string to the requested length and appends an ellipsis when the input is longer.

Keep application-specific maximum lengths and empty-value checks at the call site. Formatting is not a substitute for validating user input.

Related: distime explain render and distime explain std discord.
