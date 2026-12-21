# Views, buttons, selects, and modals

A view is a JSON component tree stored in `systems/<system>/views/`. Distime transforms readable component names and styles into Discord component values, extracts routing metadata, validates asset references, and renders the tree when a route asks for it.

The view file describes presentation. The functions behind its interactive components describe behavior.

## Render a message view

A command can name a default view with `render`:

```json
{
  "description": "List open tickets",
  "steps": [
    { "name": "load_tickets" }
  ],
  "render": "ticket-list"
}
```

The final function result supplies the view rows. An array becomes multiple rows, an object becomes one row, and an object containing a `rows` array uses that array. When there are no rows, provide an `empty` fallback in the view.

`views/ticket-list.json`:

```json
{
  "type": "container",
  "accent_color": "violet.9",
  "components": [
    {
      "type": "text_display",
      "content": "Open tickets"
    },
    {
      "type": "text_display",
      "content": "{title} — {status}",
      "each": true
    }
  ],
  "empty": "There are no open tickets."
}
```

`each: true` duplicates that component once for every row. String values interpolate `{field}` from the current row; `{index}` is the one-based row number. `each` is supported on direct children of the root `components` array. It is not a general nested loop. Flatten nested data in your function before returning it.

## Component types and styles

Common component names include `container`, `section`, `row`, `button`, `text_display`, `separator`, `thumbnail`, `media_gallery`, `file`, `string_select`, `user_select`, `role_select`, `mentionable_select`, `channel_select`, and `text_input`.

Readable button styles include `primary`, `secondary`, `success`, `danger`, and `link`. Readable text-input styles include `short` and `paragraph`. Distime translates these values into Discord's component payload.

## Interactive IDs are routes

Buttons and select menus can carry a three-character `id` and a `steps` array. Distime rewrites the ID into a `custom_id` containing a generated token, and stores the component's state in the system database. The token lets Distime recover the row-bound parameters and interaction policy when a user clicks.

IDs are exactly three Unicode grapheme clusters, cannot contain `:`, cannot contain `{` or `}`, and must be unique across the whole project. The namespace is shared by components and modal routes across all systems. Be creative, but check the current registry with `distime overview`.

A component route can declare:

- `params`: a schema for values bound from a row when the view is rendered.
- `owner_only`: only the user who caused the component to be rendered can use it.
- `limit`: the maximum total number of uses.
- `ttl`: seconds before stored state expires; the default is 30 days.
- `cooldown`: a user, channel, or guild cooldown.
- `defer`: `ephemeral`, `public`, or `update`.

Select menu values are available as `$ctx.values`. Stored component parameters are available as `$ctx.params` and are validated again when clicked. A component with `defer: "update"` acknowledges by updating the message it came from, which is useful for pagination and interactive menus.

## Modals

A modal is a view whose root `type` is `modal`. It needs a three-character `id`, a `title`, `steps`, and its input components.

```json
{
  "type": "modal",
  "id": "tkt",
  "title": "Create a ticket",
  "steps": [
    { "name": "create_ticket" }
  ],
  "components": [
    {
      "type": "text_input",
      "custom_id": "reason",
      "style": "paragraph",
      "label": "What do you need help with?",
      "required": true
    }
  ]
}
```

A function opens the modal by returning the render control:

```surql
DEFINE FUNCTION OVERWRITE fn::show_ticket_modal($ctx: object) {
    RETURN { render: "ticket-modal" };
};
```

On submission, text input values are available in `$ctx.fields`, keyed by each input's `custom_id`. Keep those field IDs distinct and stable within the modal definition.

## Colors and assets

`accent_color` accepts a built-in color family, a particular scale step such as `violet.9`, an explicit scheme token such as `slate.dark.9`, the legacy `blurple` alias, or `#RRGGBB`. A bare family resolves to step 9. Run `distime colors` to inspect all palette families and their light/dark scales.

Place uploadable files in the system's `assets/` directory. A view can refer to an asset by its literal filename using `asset`, and a message result can request attachments by asset name. Distime resolves the name against the discovered asset list rather than accepting an arbitrary path.

## Keep the view and handler in sync

A component ID connects a rendered control to a handler route. If you change or remove a control, old Discord messages may still contain the previous button. State can expire, and a handler route can change during development. Treat stale controls as a normal lifecycle case: provide a way for users to refresh the message or invoke the command again.

For exact payloads and Distime-specific sugar, use `distime spec view` and `distime spec component`.
