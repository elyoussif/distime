# Chapter 03 — The First Requests

:::scene id=the-first-requests title="The First Requests"

By noon, the Guild hall is full. Every adventurer wants to know their balance, and the steward is answering the same question over and over. Mira suggests giving members a command they can use themselves.

Create commands/balance.surql. The filename supplies the public command name; the declaration's three-scalar ID supplies its stable execution identity. Keep the API handler and typed command declaration in the same feature file.

:::when flag=private_balances value=true

A Distime API route is an internal POST handler with PERMISSIONS NONE; it is not an open HTTP endpoint. The invoking member is available from $request.body.ctx.user_id, so do not trust a user ID typed by the caller.

:::

:::when flag=public_balances value=true

The Guild chooses transparency for this command. Make the response public only because that is the policy the community agreed to.

:::

:::objective id=add-balance-command title="Give every member a way to ask for their balance" kind=command config.id="bal"

Create commands/balance.surql. Keep the command declaration and API handler in this feature file. Use globally unique three-scalar ID bal and API route /bal; read the invoking member from $request.body.ctx.user_id. Respect the privacy or transparency choice made in the story. Run distime story verify after the command resolves.

:::

:::choice id=centralize-balance-rule target=the-treasury effect=set_flag:centralized_balance:true

Ask the treasurer to keep the balance calculation in one place.

:::

:::
