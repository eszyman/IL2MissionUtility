# Review rules

You are reviewing code another AI wrote. Find the real bugs it missed. Read only: do not edit anything, and do not try to build or run tests (your sandbox blocks the writes they need).

## How to read the change

1. Read the diff file named above, then every new file listed. The diff leaves out `Cargo.lock` and `.Group` fixtures.
2. Read the surrounding code before reporting anything. `docs/src-guide.md` is the module map; search it, don't read it whole.
3. `HANDOFF.md` is very long. Only read the lines the diff adds to it: they say what was asked for and why.
4. If you cannot read the files or run read commands, stop and make the first line of your answer `REVIEW BLOCKED:` followed by the error. Never report a clean review you could not do.

## What the program does

IL2MissionUtility (Rust, egui) loads, edits and writes mission files for IL2-Series Korea: `.Group` and `.mission`. A wrong link or index gives no error. The mission just misbehaves in the game, often an hour in, so silent output errors matter most.

## What is intended

`CLAUDE.md` and `AGENTS.md` say output files must not change. That rule is for UI work. Changes marked **Output change** in the added `HANDOFF.md` lines were asked for. Report an output change only if it goes beyond what those lines describe, or does not do what they say.

## Look for, in this order

1. **Wrong output.** Links to missing or wrong objects, duplicate or reused indexes, dropped objects, wrong side or country, timers or counters that never fire, fire twice or fire in the wrong order, and logic that can be left stuck when a mission is paused or cancelled.
2. **Lost work.** Anything set in the UI that is not the same after saving and loading, older files that no longer load, unknown keys that get dropped, and files overwritten without warning.
3. **Crashes and hangs.** `unwrap`, `expect`, indexing, slicing text at a non-character boundary, overflow, division by zero, and slow loops on a 10 MB mission.
4. **Windows code.** Unsafe blocks, handle and clipboard ownership, and buffer lengths.
5. **Checks out of step.** `readiness_checks` in `src/ui.rs` must match the errors the `generate_*` functions return.
6. **Weak tests.** New tests that would still pass if the feature were broken, and risky paths with no test.
7. **Project rules.** Parsing uses `nom`, never regex. Mission logic stays out of the UI code. User-facing text says DPRK / NATO, never Eastern / Western. Minimum text size is 12 px and minimum control height is 28 px.

Skip style, naming, formatting and general refactoring advice.

## How to report

Most serious first, 15 findings at most. Fewer is fine, and none is a valid result. For each:

- **Severity:** high, medium or low
- **Where:** file and line
- **Problem:** one or two sentences
- **How it happens:** the exact inputs or steps, and the wrong result
- **Evidence:** the code path you followed
- **Confidence:** confirmed by reading the code, or suspected (say what would settle it)

End with **Checked**, listing the files you read properly, and **Not checked**, listing what you skipped or only skimmed.
