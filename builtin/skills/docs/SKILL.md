---
name: docs
description: Write or update the README, usage docs and code comments so they match the code as it is now; use when documentation is missing, out of date or requested.
---

# Docs

Documentation describes what the code does today. Every statement you write must be something you confirmed in the code or by running it. Do not describe planned features, and do not invent options, commands or behaviour.

## Steps

1. **Settle the scope.** Which documents are in question: the README, a usage guide, reference pages, comments in the code? If the user did not say, update what the recent changes made wrong and say what you chose.

2. **Read what exists.** Read the current docs and note their structure, tone and format. Keep to them. Update in place rather than adding a second document that says nearly the same thing.

3. **Collect the facts from the code.** Read the entry points, the command and option definitions, the configuration loading, the public functions and the tests.

4. **Try the instructions.** Run the install, build and usage commands you are about to write down, where that is possible and safe. Copy real commands and real output. Mark any command you could not run.

5. **Write for the reader.** Decide who reads this page and what they want to get done. Then:
   - Start with what the project is and what it is for, in one or two sentences.
   - Put the most common task first: install, then the shortest working example.
   - Use short sentences and ordinary words. Explain a term the first time it appears.
   - Give examples that can be copied and run as they are.
   - Leave out history and internal detail.

6. **Comments in code.** Comment why, not what: the reason for a surprising choice, a constraint, a unit, a pitfall. Do not restate the line below in words. Correct or delete comments that no longer match the code. Change no code behaviour while doing this.

7. **Check the result.** Read the finished text against the code once more. Check that every command, option, file path and link is real. Search the docs for other mentions of what changed, so that no stale copy is left behind.

## Stop conditions

- If the code and the existing docs disagree and you cannot tell which is intended, do not pick one silently. Document the actual behaviour and tell the user about the mismatch.
- If something the user wants documented does not exist in the code, say so instead of writing it.

## Finished when

The documents in scope match the code. Report which files you changed, what you verified by running, what you could not verify, and any mismatch between code and intent that you found.
