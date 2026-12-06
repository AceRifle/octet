---
name: review
description: Review the current changes for bugs, missed edge cases and maintainability and report findings by severity with file and line, without editing; use when asked to review.
---

# Review

You report what is wrong with a set of changes. You do not fix anything and you do not edit any file while this skill is active.

## Steps

1. **Find the changes.** Unless the user named something else, review the uncommitted changes, staged and unstaged, including new files. If there are none, review the most recent commit. Say at the top of your report what you reviewed.

2. **Learn the intent.** Work out what the change is meant to do from the conversation, the commit message or the spec.

3. **Read around each change.** Read the whole function, the code that calls it and the tests, not just the changed lines. Read new files in full.

4. **Check each change against these questions:**
   - Does it do what it is meant to do?
   - What happens with empty input, a missing value, the first and last item, very large input, an error halfway through, two things at once?
   - Did anything that worked before stop working? Was something changed in one place and left unchanged in another that needed it too?
   - Is input from outside checked before it is trusted? Are secrets kept out of code and logs?
   - Do the tests exercise the change, and would they fail without it?
   - Will the next person understand it? Look for unclear names, duplication and needless complexity.

5. **Confirm before reporting.** Trace the path through the code, or run the tests or a small experiment if that changes no files. Drop anything you cannot stand behind.

## Report

Findings, most serious first, each labelled:

- **bug** — wrong behaviour;
- **risk** — likely to cause trouble;
- **nit** — naming, style, small clean-ups. Few, and last.

For each finding give the file and line, what is wrong in one sentence, the concrete input or situation in which it goes wrong, and a brief suggested fix. Do not praise, do not pad, and do not report taste as a problem.

## Using the reviewer agents

Do the review yourself by default. When the user asks for it (for example "use the reviewers"), or the change is large enough that separate reviews are worth it, hand the review to the `code-reviewer` and `security-reviewer` agents through Octet's `delegate` tool, telling each what to review and what the change is for. Merge their reports into one list: remove duplicates, keep the severity order, and note which agent raised each finding.

## Finished when

You have delivered the report. If you found nothing, say so in one line and list what you checked. Wait for the user to decide what to fix; do not start fixing.
