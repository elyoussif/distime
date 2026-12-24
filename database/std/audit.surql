DEFINE TABLE OVERWRITE distime_audit SCHEMAFULL;
DEFINE FIELD OVERWRITE route      ON distime_audit TYPE string;
DEFINE FIELD OVERWRITE status     ON distime_audit TYPE int;
DEFINE FIELD OVERWRITE request_id ON distime_audit TYPE option<string>;
DEFINE FIELD OVERWRITE user_id    ON distime_audit TYPE option<string>;
DEFINE FIELD OVERWRITE at         ON distime_audit TYPE datetime DEFAULT time::now();

DEFINE FUNCTION OVERWRITE fn::distime::audit($req: object, $next: function) -> object {
    LET $res = $next($req);
    LET $ctx = $req.body.ctx ?? {};
    CREATE distime_audit SET
        route = $ctx.route,
        status = $res.status,
        request_id = IF $ctx.request_id IS NONE OR $ctx.request_id IS NULL
            THEN NONE ELSE $ctx.request_id END,
        user_id = IF $ctx.user_id IS NONE OR $ctx.user_id IS NULL
            THEN NONE ELSE $ctx.user_id END;
    RETURN $res;
} COMMENT "Transactional business audit. The row commits or rolls back with the API invocation; it does not record failures outside the middleware response.";
