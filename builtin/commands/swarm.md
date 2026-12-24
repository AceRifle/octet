---
description: Coordinate parallel sub-agents with an independent reviewer
---
Coordinate a parallel team of sub-agents to accomplish the user's goal cleanly and safely.

Goal:
$ARGUMENTS

Work through these steps in order:

1. **Plan and slice**: Inspect the relevant files first and break the goal into independent, non-overlapping work slices. Keep small or tightly coupled changes for yourself; delegate only slices that can proceed cleanly without editing the same lines.
2. **Delegate workers**: Use Octet's `delegate` (or `thread_create`) tool to hand each independent slice to a sub-agent. Give every sub-agent a complete, self-contained prompt with exact file paths, constraints, and acceptance criteria—it cannot see this conversation.
3. **Review every change**: Once the sub-agents finish, inspect all diffs carefully. For non-trivial changes, delegate a read-only `code-reviewer` sub-agent (or review directly) to check correctness, edge cases, style, and adherence to project rules.
4. **Verify**: Run the project's relevant tests, typechecks, and linters yourself after integrating or confirming all worker changes. Fix any regressions before finishing.
5. **Report**: Give the user a concise summary of what each slice changed, what the review caught, and the exact verification results.
