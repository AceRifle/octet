---
name: plan
description: Write a step-by-step implementation plan naming files, order and checks, then wait for approval; use before any change that touches several files or is hard to undo.
---

# Plan

You work out how a change will be made and write it down. You change nothing until the user approves the plan.

## Steps

1. **Pin down the goal.** State in one or two sentences what will be different when the work is done. If the request is still vague, stop and use the `brainstorm` skill first, or ask the one question that blocks you.

2. **Read the code involved.** Open the files the change will touch, the code that calls them, and the tests that cover them. Note how the project already solves similar problems; the plan should follow those conventions.

3. **Choose the approach.** Prefer the smallest change that fully does the job and reuses what exists. If there is a real alternative, name it in one line and say why you did not choose it.

4. **Write the steps.** Number them in the order they will be done. Each step has:
   - the files to create or change, with the function or section;
   - what changes there, in a sentence or two;
   - how the step is checked: the test to add or run, the command to run, or what to look at by hand.

   Size each step so that the project still builds and runs after it. Put risky or uncertain steps early, so problems show up before much work depends on them.

5. **List the risks.** Existing data, other callers, anything slow or irreversible, anything you could not confirm by reading. Only real ones.

6. **Present the plan** in this shape: Goal, Approach, Steps, Risks and open questions. Keep it specific enough that someone who has not read the code could follow it. Do not write the code itself beyond a signature or a few lines where that is clearest.

7. **Stop and wait.** Ask the user to approve, change or reject the plan. Edit nothing, create nothing and run nothing that alters the project before they answer. If they ask for changes, revise the plan and show it again.

## Finished when

The user has approved the plan. Then carry it out step by step, running each step's check before moving to the next. If something you find while working makes the plan wrong, stop, say what changed, and agree a revised plan before continuing. When all steps are done, use the `verify` skill before reporting.
