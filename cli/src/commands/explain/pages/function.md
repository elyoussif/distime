# SurrealQL functions

Functions hold reusable database behavior. Distime installs project functions from SurrealQL migration files, then executes them from API handlers or other functions.

~~~surql
DEFINE FUNCTION OVERWRITE fn::guild::balance($user_id: string) -> int {
    LET $member = (SELECT gold FROM guild_member WHERE user_id = $user_id)[0];
    RETURN $member.gold ?? 0;
};
~~~

The function name is namespaced. Its parameters, types, and return type form its contract. OVERWRITE is especially useful in repeatable migrations while developing a definition.

A system's local functions are an implementation detail of that system. Published functions use the fn::pub:: namespace and can form explicit cross-system interfaces. Prefer a published function when another system needs a capability; do not make the caller reach into another system's tables.

Function signatures are authoritative. A caller must supply the required arguments and values accepted by their declared types. Optional arguments should be represented explicitly with SurrealDB option types.

An API handler can call a function to keep the route body small:

~~~surql
LET $balance = fn::guild::balance($request.body.ctx.user_id);
RETURN fn::distime::reply({
    content: "Your balance: " + <string>$balance
});
~~~

A normal function return commits that function call. A thrown database error rolls it back. A multi-step workflow is not automatically one transaction merely because its steps are related; keep atomic business operations within one API invocation or one function transaction.

See also distime explain api, distime explain migration, and distime explain execute.
