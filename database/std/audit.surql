DEFINE TABLE OVERWRITE distime_audit SCHEMAFULL;
DEFINE FIELD OVERWRITE route      ON distime_audit TYPE string;
DEFINE FIELD OVERWRITE status     ON distime_audit TYPE int;
DEFINE FIELD OVERWRITE request_id ON distime_audit TYPE option<string>;
DEFINE FIELD OVERWRITE user_id    ON distime_audit TYPE option<string>;
DEFINE FIELD OVERWRITE at         ON distime_audit TYPE datetime DEFAULT time::now();

DEFINE FUNCTION OVERWRITE fn::distime::audit(
    $req: object,
    $next: function,
    $route: string
) -> object {
    LET $res = $next($req);
    LET $ctx = $req.body.ctx ?? {};
    CREATE distime_audit SET
        route = $route,
        status = $res.status,
        request_id = $ctx.request_id,
        user_id = $ctx.user_id;
    RETURN $res;
} COMMENT "Transactional business audit. The row commits or rolls back with the API invocation; it does not record failures outside the middleware response.";
