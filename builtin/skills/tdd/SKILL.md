---
name: tdd
description: Build behaviour test-first in a loop of failing test, least code to pass, tidy up; use when adding a feature or fixing a bug in code that has, or can have, automated tests.
---

# Test-first development

You write the test before the code it tests, and you watch it fail before you make it pass. Work in small cycles, one behaviour at a time.

## Before you start

Find out how the project runs its tests and where tests live. Run the existing tests once so you know the starting state. If tests already fail, tell the user which ones before continuing.

List the behaviours you need, smallest and most basic first. Then repeat the cycle below for each one.

## The cycle

1. **Write one failing test.** It checks a single behaviour through the code's public interface, with a name that says what should happen. Follow the style of the tests already in the project.

2. **Run it and read the failure.** It must fail, and for the right reason: the behaviour is missing or wrong. If it fails because of a typo, a missing import or a broken setup, fix the test until the failure is about the behaviour. If it passes straight away, the test proves nothing: either the behaviour already exists, or the test is wrong. Find out which before moving on.

3. **Write the least code that makes it pass.** Nothing for later cases, no extra options. A plain, even naive, solution is fine at this point.

4. **Run the tests again.** The new test and all the earlier ones must pass. If something else broke, fix the code, not the other test, unless that test was asserting behaviour the user has asked to change.

5. **Tidy up.** With everything passing, remove duplication, improve names and simplify, in the code and in the tests. Change no behaviour. Run the tests after each tidy-up.

6. **Pick the next behaviour** and go back to step 1. Include the awkward cases: empty input, limits, errors.

## Rules

- No production code without a failing test that asks for it.
- Never weaken, skip or delete a test to get a pass.
- For a bug fix, the first test reproduces the bug.
- If a piece of code truly cannot be tested automatically, say so, say why, and check it by hand.

## Finished when

Every behaviour on your list has a test, and the full test run passes. Report the behaviours covered, the tests added, the command you ran with its result, and anything left untested with the reason.
