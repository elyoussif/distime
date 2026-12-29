# Chapter 03 — The First Requests

:::scene id=the-first-requests title="The First Requests"

By noon, the Guild hall is full. Edda has been asked the same balance question eleven times, and each answer requires her to search a different page. Tamsin has stopped a queue from forming by reading totals aloud, but Joren points out that the people in the room never agreed to have their accounts announced.

Mira sees the problem from both sides. Members should not need to interrupt the steward for a simple answer, but a command that exposes private information would solve the wrong problem.

:::dialogue speaker=steward mood=weary

I can answer one person at a time. I cannot be the only thing standing between a member and their own record.

:::

:::dialogue speaker=skeptic mood=measured

And if the answer appears in front of the whole room, the member has lost a choice they never got to make. Convenience is not consent.

:::

Create commands/balance.surql. The filename supplies the public command name; the declaration's three-scalar ID supplies its stable execution identity. Keep the API handler and typed command declaration in the same feature file.

:::when flag=private_balances value=true

A Distime API route is an internal POST handler with PERMISSIONS NONE; it is not an open HTTP endpoint. The invoking member is available from $request.context.user_id, so do not trust a user ID typed by the caller. The Guild chose to make the member's answer private by default.

:::

:::when flag=public_balances value=true

The Guild chose transparency for this command. Make the response public only because that is the policy the community agreed to; never infer public disclosure from the fact that a command is easy to implement.

:::

:::objective id=add-balance-command title="Give every member a way to ask for their balance" kind=command config.id="bal"

Create commands/balance.surql. Keep the command declaration and API handler in this feature file. Use globally unique three-scalar ID bal and API route /bal; read the invoking member from $request.context.user_id. Respect the privacy or transparency choice made in the story. Run distime story verify after the command resolves.

:::

:::hint level=1

Keep the command declaration and API handler together in `commands/balance.surql`; the feature file is the unit Distime resolves.

:::

:::hint level=2

Use `$request.context.user_id` as the identity source. Do not accept a member ID from command options: this request context identifies the authenticated caller.

:::

The first member uses the command and gets an answer without calling Edda away from the ledger. Tamsin looks at the queue, then at the kitchen door, and announces that lunch may happen after all.

:::dialogue speaker=mira mood=relieved

A small thing, done properly, gives everyone a little time back. Now we need to make sure the answer means the same thing wherever it is asked.

:::

:::choice id=centralize-balance-rule target=the-treasury effect=set_flag:centralized_balance:true

Ask the treasurer to keep the balance calculation in one place.

:::

:::
