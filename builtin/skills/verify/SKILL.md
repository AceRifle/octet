---
name: verify
description: Check that work really works by running it and its tests and showing the evidence; use before saying anything is done, fixed, passing or ready.
---

# Verify

A claim that something works needs evidence from this session. Reading the code and concluding it looks right is not evidence. Neither is a test run from before your last edit.

## Steps

1. **List what you are about to claim.** For example: "the export button now writes a file", "the tests pass", "the build is clean". Each claim needs its own check.

2. **Go back to the request.** Read the original task or spec again and tick off each thing it asked for. Anything not done goes into the report as not done.

3. **Run the thing itself.** Start the program, call the function, open the page, or run the command the way a user would, and look at the actual result. For a bug fix, run the original reproduction. Try at least one case beyond the obvious one: empty input, a wrong value, the second time through.

4. **Run the automated checks** the project has: tests, build, type check, lint. Run them in full after your final edit. Read the output to the end; do not rely on the last line alone. Note the numbers: how many passed, failed, were skipped.

5. **Look at what you changed.** Read your own diff once from top to bottom. Remove leftover debugging output, commented-out code and files you did not mean to create.

6. **If a check fails,** do not report done. Fix the problem (use the `debug` skill if the cause is not obvious), then start again from step 3. A failure that was already there before your work still gets reported, with the evidence that it is not yours.

## Report

Write it in three parts:

- **Checked and working** — each claim with the command or action you ran and the result you saw. Quote the relevant output lines.
- **Checked and not working** — anything that failed and is still failing.
- **Not checked** — everything you could not or did not run, and why (no test exists, needs an account, needs a device, would cost money, took too long).

Use exact words. Say "passes" only for something you ran and saw pass. Say "not run" for everything else. Do not write "should work", "probably fine" or "done" over an unchecked item.

## Finished when

Every claim in your answer is backed by a check you ran after your last edit, or is listed under "Not checked". If nothing could be run at all, say that first, in one plain sentence, before anything else.
