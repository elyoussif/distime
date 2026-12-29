# Chapter 04 — The Guild's Treasury

:::scene id=the-treasury title="The Guild's Treasury"

Tamsin has pinned three versions of the Guild's balance calculation to the treasury wall. They began as copies of the same rule. One now includes a seasonal credit, another rounds a correction differently, and the third still uses last month's field name. Members who ask the same question are receiving different answers.

Edda has not slept much. She has spent the morning comparing entries and marking which totals can still be explained. Mira offers to take the next shift, but Edda refuses to hand over a ledger she cannot yet defend.

:::dialogue speaker=quartermaster mood=frustrated

I can keep fixing the copies. I cannot promise I will remember which copy I fixed when the next request arrives. We are building a Guild, not a test of how long one person can stay awake.

:::

:::dialogue speaker=steward mood=focused

The rule for a balance should have one meaning. A seasonal credit may be a separate decision, but it must not quietly change what the word balance means.

:::

Move the shared calculation into fn::guild::balance in migrations/R__functions.surql. The feature handler should ask the function for the answer instead of knowing how the ledger is shaped. Keep genuinely different policy decisions explicit at the feature that owns them; centralising a calculation does not mean hiding every business choice in one giant function.

Mira also notices a purchase that was charged twice after a slow connection. Stable business identities and unique constraints make retries safer; a transaction cannot undo a Discord network request that happens after commit.

:::when flag=centralized_balance value=true

Edda remembers that you wanted one authoritative calculation. She asks you to preserve the reason for the change as well as the new function, so the next steward knows which copies were retired and why.

:::

:::objective id=extract-shared-balance-function title="Give the treasury one authoritative balance calculation" kind=migration_file config.path="R__functions.surql"

Create migrations/R__functions.surql and move the Guild balance query into fn::guild::balance with a typed user ID and integer result. Keep reusable database behaviour in migrations rather than copying the same query into multiple handlers. Keep separate policy decisions explicit where they belong. Run distime story verify after the repeatable migration applies.

:::

:::hint level=1

Move the calculation, not the privacy policy. The function should calculate one member's balance; each handler still decides who may see it.

:::

:::hint level=2

Give the function an explicit user-ID parameter type and integer return type so every caller shares one stable contract.

:::

When the new function resolves, Tamsin removes the three old copies from the work board. She does not throw the pages away. Edda files them with a note explaining why the calculation changed, so a future correction will not resurrect an old rule by accident.

:::dialogue speaker=mira mood=relieved

That is what I wanted the ledger to do. Not make every answer identical because people are identical, but make the same question mean the same thing wherever it is asked.

:::

:::choice id=open-marketplace target=the-marketplace

Use the shared ledger to open the Guild marketplace.

:::

:::
