# Lantern Guild campaign authoring

The story engine loads its campaign from:

\`\`\`text
.distime/story/campaigns/lantern-guild.json
\`\`\`

On first use, Distime copies the bundled campaign into this location. You can edit the JSON while Distime is running; the next \`distime story\` invocation loads and validates the file again. A malformed or incompatible file is never silently replaced.

## Versioning

- \`format_version\` identifies the JSON schema understood by the installed Distime binary. It is currently \`1\`.
- \`version\` identifies the campaign content. Increase it when a content change would make an existing save unsafe to resume.
- Scene IDs and choice IDs are stable save identities. Keep them stable when only changing prose or labels. Do not repurpose an old ID for a different decision.

## Scene structure

A scene has a stable \`id\`, a display \`title\`, ordered \`paragraphs\`, ordered \`choices\`, and an \`ending\` flag.

A paragraph may include a \`when\` condition. A choice may include a \`when\` condition and an \`effect\`. The current effect format is:

\`\`\`json
{
  "kind": "set_flag",
  "flag": "helped_mira",
  "value": true
}
\`\`\`

A condition uses the same flag and a required boolean value. Flags are produced only by choice effects, and the validator rejects a condition that references a flag no choice can set.

## Graph rules

\`distime story validate\` checks the campaign before play:

- Campaign, scene, and choice IDs must be stable slugs and unique.
- The start scene and every choice destination must exist.
- Every scene must be reachable from the start scene.
- Every scene must have narrative content.
- A non-ending scene must offer choices; an ending must not.
- Conditional flags must be set by at least one choice.
- The campaign must declare at least one ending.

The bundled JSON is the template. Keep a copy outside \`.distime/\` if you want to preserve custom campaign edits across project cleanup.
