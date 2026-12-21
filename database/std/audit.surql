DEFINE TABLE OVERWRITE distime_audit SCHEMAFULL;
DEFINE FIELD OVERWRITE route      ON distime_audit TYPE string;
DEFINE FIELD OVERWRITE status     ON distime_audit TYPE int;
DEFINE FIELD OVERWRITE request_id ON distime_audit TYPE option<string>;
DEFINE FIELD OVERWRITE user_id    ON distime_audit TYPE option<string>;
DEFINE FIELD OVERWRITE at         ON distime_audit TYPE datetime DEFAULT time::now();

DEFINE FUNCTION OVERWRITE fn::distime::audit($req: object, $next: function) -> object {
    LET $res = $next($req);
    CREATE distime_audit SET
        route = $req.body.ctx.route,
        status = $res.status,
        user_id = $req.body.ctx.user_id;
    RETURN $res;
} COMMENT "Runs after the handler. Survives a handler failure — the savepoint rolls back the handler, not this.";
