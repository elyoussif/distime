# Transactional business audit

The audit module defines the distime_audit table and fn::distime::audit middleware.

## Middleware contract

~~~surql
fn::distime::audit($req: object, $next: function) -> object
~~~

The middleware calls the next API middleware/handler, then records the request context's route, returned HTTP status, request ID, user ID, and audit timestamp.

Attach it to an event API in its owning feature source. The filename supplies the Gateway event name; the three-scalar ID supplies the API route:

~~~surql
DEFINE API OVERWRITE "/aud"
    FOR post
    MIDDLEWARE fn::distime::audit()
    PERMISSIONS NONE
    THEN {
        fn::distime::none();
    };

RETURN fn::distime::declare::event({
    id: "aud",
    ignore_bots: false,
    channels: []
});
~~~

## Important transaction semantics

This is a business audit row inside the handler's transaction. If the API response commits, the audit row commits. If the handler response rolls back, the audit row rolls back too. It is not a separate invocation log that survives a rollback or records errors that occur before the middleware reaches the handler.

Keep secrets and full untrusted payloads out of audit rows. Record the smallest set of identifiers and outcomes needed to explain a business decision.

Related: distime explain execute and distime explain std middleware.
