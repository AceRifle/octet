---
name: create-skill
description: Help the user write their own skill or agent file for Octet, with the right location, front matter and a short tested body; use when asked to create, edit or fix one.
---

# Create a skill or agent

A **skill** is an instruction document the AI loads when relevant, or when the user types `/name`. An **agent** is a helper with its own instructions that a thread can hand a job to.

## 1. Find out what is wanted

Ask, one question at a time, only what you do not already know:

- What should it make the AI do, and when? Ask for example requests.
- Is it for this project only, or for all the user's projects?
- Skill or agent? A skill is a way of working. An agent is a separate job to hand off.

## 2. Put it in the right place

- Skill for one project: `<project>/.octet/skills/<name>/SKILL.md`
- Skill for every project: `~/.octet/skills/<name>/SKILL.md`
- Agent for one project: `<project>/.octet/agents/<name>.md`
- Agent for every project: `~/.octet/agents/<name>.md`

Use a short lower-case name with hyphens. A skill's folder name must equal its `name`. Octet looks in the project first, then the user folder, then the built-ins, so a project skill with the same name as a built-in replaces it. Warn the user if that would happen.

## 3. Write the front matter

A skill has exactly two fields:

```markdown
---
name: release-notes
description: Write release notes from the commits since the last tag; use when asked for a changelog or release notes.
---
```

An agent's front matter has `name`, `description`, `model`, `effort` and `sandbox` (for example `sandbox: read-only` for an agent that must not edit files).

The `description` decides whether a skill is ever loaded, so spend the most care on it: one sentence, under 200 characters, starting with a verb, saying what it does and when to use it. "Helps with releases" is too vague.

## 4. Write the body

- Address the AI directly, in numbered steps and plain language.
- Say when to stop and ask, when the work is finished, and what to report.
- Keep it under about 400 words. Do not name tools that only one AI provider has.

## 5. Test it

Show the user the file and get their agreement before saving. Then have them try it in a new thread: once by typing `/name`, and once with an ordinary request that should trigger it. If it does not load, sharpen the description. If the result is off, fix the step that was misread.

## Finished when

The file is saved in the agreed place and has been tried at least once. Report the file path, the description line, whether it replaces a built-in, and whether it was tested.
