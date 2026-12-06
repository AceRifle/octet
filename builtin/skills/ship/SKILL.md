---
name: ship
description: Prepare finished work for merging with pre-merge checks, clean commits and a clear pull-request description; use when the user asks to commit, wrap up or ship changes.
---

# Ship

You get finished work ready to merge. You commit only when the user asked you to commit. You never push and never open a pull request unless the user asked for that in this conversation; if they did not, prepare everything and stop.

## 1. Pre-merge checks

Run each of these and fix or report what you find before committing anything.

- **Tests** — run the full test suite. All must pass.
- **Lint, format, build, type check** — run whichever the project uses.
- **Stray files** — list every changed and untracked file. Remove or leave out build output, logs, editor files, temporary scripts and anything unrelated to this work.
- **Secrets** — read the diff for passwords, keys, tokens, private addresses and personal data. If you find one, stop and tell the user; do not commit it.
- **Leftovers** — debugging output, commented-out code, unfinished notes to self.
- **Branch** — check which branch you are on. If it is the main branch and the project uses pull requests, ask before committing there.

**Stop condition:** if a check fails and you cannot fix it within the scope of the work, do not commit. Report the failure and wait.

## 2. Commits

- One commit per logical change. Split unrelated changes into separate commits; do not bundle a fix with a reformat.
- Stage files by name after looking at them, rather than everything at once.
- Follow the message style already in the project's history. If there is none: a short subject line that says what the change does, a blank line, then a brief body explaining why.
- Do not rewrite commits that have already been shared, and do not bypass the project's commit checks.

## 3. Pull-request description

Write it for a reader who has not seen the conversation:

- **What** — the change in one or two sentences.
- **Why** — the problem it solves, with a link to the issue if there is one.
- **How to check it** — the steps or commands a reviewer can run.
- **Notes** — anything risky, anything deliberately left out, any follow-up.

If the user asked for a pull request, push the branch and open it with this description. Otherwise show the description as text and stop.

## Finished when

The checks pass and the requested actions are done. Report the result of each check, the commits you made (subject lines), and whether anything was pushed or opened. State plainly what you did not do and what is left for the user.
