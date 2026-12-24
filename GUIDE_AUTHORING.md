# Writing the Distime guide

The guide is a collection of Markdown story chapters. **You can edit the story and add chapters without changing Rust code.** The build script discovers every Markdown file in the chapter directory and compiles it into Distime.

## Where the chapters live

Edit or add files under:

~~~text
cli/src/commands/guide/chapters/
~~~

A chapter filename starts with a number, a hyphen, and a readable slug:

~~~text
29-lantern-10-the-festival-opens.md
~~~

The numeric prefix controls reading order. The build script removes that first numeric prefix when it creates the public chapter slug, so the example above is opened with:

~~~sh
distime guide lantern-10-the-festival-opens
~~~

Use the next available number to insert a chapter after the existing episodes. Numbers do not need to be consecutive, but filenames determine their order. Do not put templates, notes, or drafts in the chapters directory: every Markdown file there becomes a published guide chapter.

## Chapter structure

Start every chapter with one level-one Markdown heading:

~~~markdown
# Chapter 10 — The Festival Opens
~~~

The first prose paragraph after the heading becomes the short description shown in the chapter picker and plain-text index. Write it as a useful one- or two-sentence summary, not as dialogue that only makes sense halfway through the scene.

After that, write the story in normal Markdown. Dialogue is just prose:

~~~markdown
Mira checks the ledger. “We have one more thing to prepare,” she says.
~~~

Use paragraphs, emphasis, inline code, lists, quotations, links, tables, and fenced code examples where they help teach the concept. Keep the episode continuous: prefer transitions in the narration over breaking the story into lesson headings.

All commands and code examples should match the current Distime version. The story is not a sandbox: commands shown to readers are real commands they may run in their own project.

## Interactive objectives

An objective is a small block embedded in the narrative. It pauses the story and asks the reader to answer before the next beat appears.

The first supported objective type is a multiple-choice question. Write it like this:

~~~text
:::objective
prompt: Which command checks the project before it runs?
answer: 2
hint: Think about the command that validates the project.
option: distime run
option: distime lint
option: distime new my-bot
:::
~~~

The supported fields are:

| Field | Required | Meaning |
|---|---|---|
| prompt | Yes | The question shown to the reader. |
| answer | Yes | The correct option number, starting at 1. |
| option | At least twice | One answer choice. Repeat this field for each option. |
| hint | No | Guidance shown after an incorrect answer. |

The answer number refers to the order of the option lines. The correct answer and hint metadata are not printed as part of the question. An incorrect answer keeps the reader on the same beat and shows the hint; a correct answer unlocks the next beat.

Objectives split the surrounding prose into story beats. Put a blank line before and after an objective so the chapter is easy to read in a text editor.

The current prototype supports choice objectives only. Command execution, true/false questions, project-state checks, and branching outcomes are not part of the format yet. Do not invent new directive names: the validator will reject unknown fields.

## Preview and validate

From the repository root, build Distime and run:

~~~sh
cargo run -p cli -- guide
cargo run -p cli -- guide lantern-01-place-to-gather
cargo run -p cli -- guide validate
~~~

When attached to a terminal:
- **distime guide** opens the chapter picker. Use Up/Down or j/k to choose an episode and Enter to open it.
- **distime guide <slug>** opens the interactive story. Use Enter or Right to advance narration, Up/Down to scroll or select, Left to revisit the previous beat, and q or Esc to leave.
- **distime guide validate** checks that chapters were discovered, slugs are unique, titles and summaries exist, and objective blocks are valid.

When output is redirected or no interactive terminal is available, Distime uses its text renderer instead. Objectives remain visible as numbered questions, but no answers are revealed and no interaction is required. Add --json to the guide command for structured content rather than a terminal page.

## Adding a chapter

1. Copy GUIDE_CHAPTER_TEMPLATE.md into the chapter directory.
2. Rename it using the next numeric prefix and a descriptive slug.
3. Update the chapter number, title, opening summary, and story.
4. Add objectives where a reader should stop and think.
5. Run distime guide validate.
6. Run the new chapter by its generated slug and check the previous and next episodes for narrative continuity.

You do not need to edit build.rs, the Rust chapter registry, or a hard-coded chapter list. If a new Markdown file does not appear, check that it is in the exact chapter directory and has the .md extension.

## Authoring checklist

- The filename has a numeric prefix and a descriptive slug.
- The chapter starts with a single # title.
- The opening prose paragraph gives a useful index summary.
- Dialogue and instruction are woven into the episode.
- Code fences are closed and examples are copyable.
- Every objective has a prompt, a valid one-based answer, and at least two options.
- The chapter's concepts agree with the current reference library.
- distime guide validate succeeds.
