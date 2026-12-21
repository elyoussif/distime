DEFINE TABLE OVERWRITE distime_route SCHEMAFULL;
DEFINE FIELD OVERWRITE path        ON distime_route TYPE string;
DEFINE FIELD OVERWRITE kind        ON distime_route TYPE distime_route_kind;
DEFINE FIELD OVERWRITE system      ON distime_route TYPE distime_identifier;
DEFINE FIELD OVERWRITE defer       ON distime_route TYPE option<distime_defer>;
DEFINE FIELD OVERWRITE render      ON distime_route TYPE option<distime_identifier>;
DEFINE FIELD OVERWRITE cron        ON distime_route TYPE option<distime_cron>;
DEFINE FIELD OVERWRITE owner_only  ON distime_route TYPE bool DEFAULT false;
DEFINE FIELD OVERWRITE use_limit   ON distime_route TYPE option<distime_count>;
DEFINE FIELD OVERWRITE ttl_secs    ON distime_route TYPE option<distime_count>;
DEFINE FIELD OVERWRITE params      ON distime_route TYPE option<object>;
DEFINE FIELD OVERWRITE ignore_bots ON distime_route TYPE bool DEFAULT false;
DEFINE FIELD OVERWRITE channels    ON distime_route TYPE array<distime_snowflake> DEFAULT [];
DEFINE INDEX OVERWRITE distime_route_path ON distime_route FIELDS path UNIQUE;

DEFINE FUNCTION OVERWRITE fn::distime::declare($path: string, $spec: object) -> record<distime_route> {
    LET $split = string::split($path);

    LET $row = UPSERT type::record('distime_route', crypto::md5($path))
        SET path = $path, kind = $split.1, system = $split.0,
            defer = $spec.defer, render = $spec.render, cron = $spec.cron,
            owner_only = $spec.owner_only ?? false,
            use_limit = $spec.use_limit, ttl_secs = $spec.ttl_secs,
            params = $spec.params,
            ignore_bots = $spec.ignore_bots ?? false,
            channels = $spec.channels ?? [];

    RETURN $row.id;
} COMMENT 'Declare runtime policy for an API path.';


fn::distime::declare::command({
    name: ""
})
