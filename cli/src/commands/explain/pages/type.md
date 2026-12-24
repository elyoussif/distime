# Types and contracts

SurrealDB types let a project state what values it accepts. They are not just annotations: schema fields and function arguments can enforce constraints at the database boundary.

Distime's standard library installs semantic aliases for Discord identifiers, such as distime_user_id, distime_channel_id, and distime_role_id. These aliases are based on a constrained snowflake string.

~~~surql
DEFINE TABLE OVERWRITE guild_member SCHEMAFULL;
DEFINE FIELD OVERWRITE user_id ON guild_member TYPE distime_user_id;
DEFINE FIELD OVERWRITE gold ON guild_member TYPE int DEFAULT 0;
DEFINE INDEX OVERWRITE guild_member_user ON guild_member FIELDS user_id UNIQUE;
~~~

An object type describes the accepted fields of an object. A union type restricts a value to a finite set of members. Distime's standard library uses unions for effect kinds, response states, and other values that should not drift into arbitrary strings.

Scalar and object definitions in the standard library are re-applied with DEFINE TYPE OVERWRITE. Union types have different evolution constraints: changing members is a schema migration, not a casual overwrite.

A function signature such as fn::guild::balance($user_id: distime_user_id) -> int is an executable contract. A route must call it with compatible values and handle the declared result.

Related: distime spec, distime explain function, and the DTM-3xxx family.
