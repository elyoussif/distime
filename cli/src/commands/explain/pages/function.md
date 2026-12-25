# SurrealQL functions

Functions hold reusable database behavior. Put shared schema and functions used across multiple features in SurrealQL migrations. Put feature-specific helper functions beside the feature's API and declaration in its `.surql` source file. Distime installs both before executing the application.

~~~surql
DEFINE FUNCTION OVERWRITE fn::guild::balance($user_id: string) -> int {
    LET $member = (SELECT gold FROM guild_member WHERE user_id = $user_id)[0];
    RETURN $member.gold ?? 0;
};
~~~

The function name is namespaced. Its parameters, types, and return type form its contract. OVERWRITE is especially useful in repeatable migrations while developing a definition.

Local functions are implementation details of the application. Published functions use the fn::pub:: namespace and provide an explicit typed boundary between handlers. Prefer a published function when a handler needs a well-defined function contract; handlers share the same application database.

Function signatures are authoritative. A caller must supply the required arguments and values accepted by their declared types. Optional arguments should be represented explicitly with SurrealDB option types.

A feature-local helper can sit directly above its API definition in the same file. The final statement returns the feature's typed declaration:

~~~surql
DEFINE FUNCTION OVERWRITE fn::app::balance($user_id: string) -> int {
    RETURN 0;
};

DEFINE API OVERWRITE "/commands/balance"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::reply({
            content: "Balance: " + <string>fn::app::balance($request.body.ctx.user_id)
        });
    };

RETURN fn::distime::declare::command("balance", {
    description: "View your balance",
    options: []
});
~~~

An API handler can call a shared or feature-local function to keep the route body small:

~~~surql
LET $balance = fn::guild::balance($request.body.ctx.user_id);
RETURN fn::distime::reply({
    content: "Your balance: " + <string>$balance
});
~~~

A normal function return commits that function call. A thrown database error rolls it back. A multi-step workflow is not automatically one transaction merely because its steps are related; keep atomic business operations within one API invocation or one function transaction.

See also distime explain api, distime explain migration, and distime explain execute.
