---
name: debug
description: Find and fix the real cause of a failure by reproducing, isolating, explaining, fixing and confirming; use for any bug, failing test, crash or unexpected behaviour.
---

# Debug

Work through the five stages in order. Do not edit any project code until stage 1 is complete. Do not try fixes to see whether they help; every change must follow from something you have observed.

## 1. Reproduce

Run the failing test, command or steps and see the failure yourself. Note the exact command and output. If there is no quick way to trigger it, write the smallest test or script that does.

**Stop condition:** if you cannot reproduce the problem, change nothing. Tell the user what you tried and what you saw, and ask for what is missing: exact steps, input, version, environment, logs.

## 2. Isolate

Read the whole error message and stack trace; they usually name the place. Then narrow it down:

- Find the last point where the data was still right and the first point where it was wrong.
- Halve the search: cut the input, switch off parts, or check what changed recently in version control if it used to work.
- Add temporary logging when reading is not enough. Keep a note of everything you add.

## 3. Root cause

State the cause in one sentence that names a mistake in the code or a wrong assumption, not just a symptom ("the value was empty" is a symptom; why it was empty is the cause). Test the explanation: it must account for everything you observed, including when the problem does not happen. If it leaves something unexplained, go back to stage 2.

## 4. Fix

Make the smallest change that corrects the cause. Do not cover it with a retry, a catch-all error handler or a special case for the one failing input. If the same mistake exists elsewhere, tell the user.

## 5. Confirm

Run the reproduction from stage 1 again and see it pass. Keep it as a regression test where the project has tests. Run the surrounding tests to make sure nothing else broke. Remove all temporary logging. Then apply the `verify` skill.

**Stop condition:** if two fixes in a row have not worked, stop editing. Your explanation of the cause is wrong; go back to stage 2 with what you have learned.

## Finished when

The reproduction passes and the nearby tests pass. Report:

- **Cause** — what was wrong and where (file and line), in plain language.
- **Fix** — what you changed.
- **Proof** — what you ran before and after, with the results.
- Anything related you noticed but did not change.

If you did not find the cause, say so, and report what you ruled out and what you would try next.
