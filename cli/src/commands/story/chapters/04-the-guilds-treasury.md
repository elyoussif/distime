# Chapter 04 — The Guild's Treasury

:::scene id=the-treasury title="The Guild's Treasury"

By the end of the week, the balance query has been copied into three handlers. One copy has been changed to include a bonus; the others have not. Two members are receiving different answers to the same question.

Move the shared calculation into fn::guild::balance in migrations/R__functions.surql. The feature handler should ask the function for the answer instead of knowing how the ledger is shaped.

Mira also notices a purchase that was charged twice after a slow connection. Stable business identities and unique constraints make retries safer; a transaction cannot undo a Discord network request that happens after commit.

:::objective id=extract-shared-balance-function title="Give the treasury one authoritative balance calculation" kind=migration_file config.path="R__functions.surql"

Create migrations/R__functions.surql and move the guild balance query into fn::guild::balance with a typed user ID and integer result. Keep reusable database behavior in migrations rather than copying the same query into multiple handlers. Run distime story verify after the repeatable migration applies.

:::

:::choice id=open-marketplace target=the-marketplace

Use the shared ledger to open the Guild marketplace.

:::

:::
