# Formatting helpers

Formatting helpers produce strings for Discord messages and views. They do not replace validation or message policy.

## Mentions and channels

- fmt::user($id: string) -> string returns a Discord user mention.
- fmt::role($id: string) -> string returns a role mention.
- fmt::channel($id: string) -> string returns a channel mention.

Creating a mention string does not guarantee it will notify anyone. Distime suppresses mention parsing for outbound messages by default unless the message payload explicitly declares an allowed_mentions policy.

## Timestamps

fmt::time($at: datetime, $style: option<string>) -> string formats a Discord timestamp token. Supported styles are t, T, d, D, f, F, and R; the default is f.

## Text helpers

- fmt::escape($text: string) -> string escapes Markdown-sensitive characters before interpolation. It is not an HTML sanitizer and does not suppress Discord mentions.
- fmt::code($text: string, $lang: option<string>) -> string wraps text in a fenced code block and neutralizes embedded triple-backtick sequences.
- fmt::truncate($text: string, $max: int) -> string cuts text to the requested length and appends an ellipsis when it is longer.

Keep application-specific maximum lengths and empty-value checks at the call site. Formatting is not a substitute for validating user input.

Related: distime explain render and distime explain std discord.
