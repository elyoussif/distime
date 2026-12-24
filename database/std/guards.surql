DEFINE TABLE OVERWRITE distime_cooldown SCHEMAFULL;
DEFINE FIELD OVERWRITE key        ON distime_cooldown TYPE string;
DEFINE FIELD OVERWRITE expires_at ON distime_cooldown TYPE datetime;
DEFINE INDEX OVERWRITE distime_cooldown_key ON distime_cooldown FIELDS key UNIQUE;

DEFINE FUNCTION OVERWRITE fn::distime::guard::cooldown(
    $req: object,
    $next: function,
    $scope: distime_cooldown_scope,
    $window: duration
) -> object {
    LET $ctx = $req.body.ctx;
    LET $subject = IF $scope = "channel" THEN $ctx.channel_id
                   ELSE IF $scope = "guild" THEN $ctx.guild_id
                   ELSE $ctx.user_id END;
    IF $subject IS NONE OR $subject IS NULL {
        RETURN fn::distime::deny(400, "This cooldown scope is unavailable for this request.");
    };
    LET $key = $ctx.route + ":" + $scope + ":" + $subject;
    LET $now = time::now();
    LET $hit = (SELECT expires_at FROM distime_cooldown WHERE key = $key)[0];
    IF $hit != NONE AND $hit.expires_at > $now {
        RETURN fn::distime::refuse(429, "Slow down — try again shortly.");
    };
    UPSERT type::record('distime_cooldown', crypto::md5($key))
        SET key = $key, expires_at = $now + $window;
    RETURN $next($req);
} COMMENT "Durable cooldown. refuse() keeps the bucket even though the request is rejected.";

DEFINE FUNCTION OVERWRITE fn::distime::guard::owner_only($req: object, $next: function) -> object {
    LET $ctx = $req.body.ctx;
    LET $owner = $ctx.params.owner ?? $ctx.options.owner;
    LET $actor = $ctx.user_id;
    IF $owner IS NONE OR $owner IS NULL OR $actor IS NONE OR $actor IS NULL OR $actor != $owner {
        RETURN fn::distime::deny(403, "Only the person who started this can use it.");
    };
    RETURN $next($req);
} COMMENT "Requires an explicit owner parameter and a known interaction actor.";

DEFINE FUNCTION OVERWRITE fn::distime::guard::permissions_any(
    $req: object,
    $next: function,
    $bits: string
) -> object {
    LET $have = $req.body.ctx.permissions ?? "0";
    IF (<int>$have & <int>$bits) = 0 {
        RETURN fn::distime::deny(403, "You do not have any of the required permissions.");
    };
    RETURN $next($req);
} COMMENT "Allows the request when any requested Discord permission bit is present.";

DEFINE FUNCTION OVERWRITE fn::distime::guard::permissions_all(
    $req: object,
    $next: function,
    $bits: string
) -> object {
    LET $have = $req.body.ctx.permissions ?? "0";
    LET $required = <int>$bits;
    IF (<int>$have & $required) != $required {
        RETURN fn::distime::deny(403, "You do not have all the required permissions.");
    };
    RETURN $next($req);
} COMMENT "Allows the request only when every requested Discord permission bit is present.";

DEFINE FUNCTION OVERWRITE fn::distime::guard::permissions(
    $req: object,
    $next: function,
    $bits: string
) -> object {
    RETURN fn::distime::guard::permissions_any($req, $next, $bits);
} COMMENT "Compatibility alias for permissions_any().";

DEFINE FUNCTION OVERWRITE fn::distime::guard::roles_any(
    $req: object,
    $next: function,
    $any: array<string>
) -> object {
    LET $have = $req.body.ctx.roles ?? [];
    IF array::len(array::intersect($have, $any)) = 0 {
        RETURN fn::distime::deny(403, "You need one of the required roles.");
    };
    RETURN $next($req);
};

DEFINE FUNCTION OVERWRITE fn::distime::guard::roles_all(
    $req: object,
    $next: function,
    $all: array<string>
) -> object {
    LET $have = $req.body.ctx.roles ?? [];
    IF array::len(array::intersect($have, $all)) != array::len(array::distinct($all)) {
        RETURN fn::distime::deny(403, "You need all of the required roles.");
    };
    RETURN $next($req);
};

DEFINE FUNCTION OVERWRITE fn::distime::guard::roles(
    $req: object,
    $next: function,
    $any: array<string>
) -> object {
    RETURN fn::distime::guard::roles_any($req, $next, $any);
} COMMENT "Compatibility alias for roles_any().";

DEFINE TABLE OVERWRITE distime_once SCHEMAFULL;
DEFINE FIELD OVERWRITE key ON distime_once TYPE string;
DEFINE FIELD OVERWRITE at  ON distime_once TYPE datetime DEFAULT time::now();
DEFINE INDEX OVERWRITE distime_once_key ON distime_once FIELDS key UNIQUE;

DEFINE FUNCTION OVERWRITE fn::distime::guard::once($req: object, $next: function, $key: string) -> object {
    CREATE distime_once SET key = $key;  -- unique index makes the second attempt fail
    RETURN $next($req);
} COMMENT "Idempotency. A duplicate key fails the handler, rolling back its writes.";
