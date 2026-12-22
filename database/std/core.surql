DEFINE TABLE IF NOT EXISTS distime_meta SCHEMALESS;

DEFINE FUNCTION OVERWRITE fn::distime::render($view: string, $rows: any) -> object {
    RETURN { status: 200, body: { "$distime": "render", view: $view, rows: $rows, tx: "commit" } };
} COMMENT "Render a view with rows. The runtime owns the Discord payload.";

DEFINE FUNCTION OVERWRITE fn::distime::modal($view: string, $params: object) -> object {
    RETURN { status: 200, body: { "$distime": "render", view: $view, rows: [], params: $params, tx: "commit" } };
};

DEFINE FUNCTION OVERWRITE fn::distime::reply($payload: any) -> object {
    RETURN { status: 200, body: { "$distime": "reply", payload: $payload, tx: "commit" } };
};

DEFINE FUNCTION OVERWRITE fn::distime::choices($choices: distime_choices) -> object {
    RETURN { status: 200, body: { "$distime": "choices", choices: $choices, tx: "commit" } };
};

DEFINE FUNCTION OVERWRITE fn::distime::none() -> object {
    RETURN { status: 200, body: { "$distime": "none", tx: "commit" } };
};

-- deny: business refusal. Nothing this handler wrote should persist.
DEFINE FUNCTION OVERWRITE fn::distime::deny($status: distime_http_status, $message: string) -> object {
    RETURN { status: $status, body: { "$distime": "deny", message: $message, tx: "rollback" } };
} COMMENT "Refuse and roll back. Use refuse() when the refusal itself is state worth keeping.";

-- refuse: the refusal IS state — cooldown buckets, attempt counters, audit.
DEFINE FUNCTION OVERWRITE fn::distime::refuse($status: distime_http_status, $message: string) -> object {
    RETURN { status: $status, body: { "$distime": "deny", message: $message, tx: "commit" } };
};
