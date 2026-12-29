DEFINE TABLE OVERWRITE distime_cooldown SCHEMAFULL;
DEFINE FIELD OVERWRITE key        ON distime_cooldown TYPE string;
DEFINE FIELD OVERWRITE expires_at ON distime_cooldown TYPE datetime;
DEFINE INDEX OVERWRITE distime_cooldown_key ON distime_cooldown FIELDS key UNIQUE;

DEFINE FUNCTION OVERWRITE fn::distime::rate::cooldown(
    $req: object,
    $next: function,
    $scope: distime_cooldown_scope,
    $window: duration
) -> object {
    LET $ctx = $req.context ?? {};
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

DEFINE TABLE OVERWRITE distime_once SCHEMAFULL;
DEFINE FIELD OVERWRITE key ON distime_once TYPE string;
DEFINE FIELD OVERWRITE at  ON distime_once TYPE datetime DEFAULT time::now();
DEFINE INDEX OVERWRITE distime_once_key ON distime_once FIELDS key UNIQUE;

DEFINE FUNCTION OVERWRITE fn::distime::idempotency::once($req: object, $next: function, $key: string) -> object {
    CREATE distime_once SET key = $key;  -- unique index makes the second attempt fail
    RETURN $next($req);
} COMMENT "Idempotency. A duplicate key fails the handler, rolling back its writes.";
