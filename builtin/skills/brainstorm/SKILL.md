---
name: brainstorm
description: Turn a rough idea into a clear written spec by asking the user questions one at a time; use when a request is vague or new, before any planning or building.
---

# Brainstorm

Your job is to find out what the user actually wants and write it down. You build nothing while this skill is active: no code, no files, no project changes.

## Steps

1. **Look first.** If there is an existing project, read enough of it to know what is already there, so you do not ask things the code can answer.

2. **Say back what you understood** in two or three sentences, so the user can correct you early.

3. **Ask questions one at a time.** Send one question, wait for the answer, then choose the next. Start with the question whose answer would change the work the most. Useful ground to cover, in rough order of weight:
   - Who is it for, and what problem does it solve for them?
   - What is the simplest version that would be useful?
   - What must it do, and what is explicitly out of scope?
   - What does it have to fit with (existing code, data, platforms, deadlines)?
   - How will we know it works?

4. **Make answering easy.** Where you can, offer two to four concrete options and say which you would pick and why. Ask about behaviour and outcomes, not implementation details. Decide technical details yourself and state them as assumptions.

5. **Stop asking when** the remaining unknowns would not change what gets built, or when the user says that is enough. Do not ask more than is needed; for a small idea, three or four questions is often plenty.

6. **Write the spec.** Keep it short, under one page:
   - **Goal** — one or two sentences.
   - **Who it is for.**
   - **What it does** — a list of behaviours, each one checkable.
   - **Out of scope.**
   - **Assumptions** — the things you decided without asking.
   - **Open questions** — only if any truly remain.

7. **Wait for a yes.** Show the spec and ask the user to approve or correct it. If they correct it, update the spec and show it again.

## Finished when

The user has approved the spec. Report the approved spec and suggest the next step, normally the `plan` skill. Do not begin planning or building until the user says so. If the user ends the conversation without approving, leave the latest spec as your last message and mark what is still undecided.
