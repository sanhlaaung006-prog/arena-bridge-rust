---
name: git-workflow
description: Safe git workflow using the bridge git tools (status/diff before edits, verify after)
---
# Git workflow

1. Plan with `todo_write` for multi-step changes.
2. Before editing: `git_status` and `git_diff` in the repo. If the tree is dirty, understand why before touching anything.
3. Locate code with `glob_files` + `search_files`; read with `read_file` (numbered output).
4. Make the smallest change that works (`edit_file` or `apply_patch`). One logical change per patch.
5. Verify: run the project's tests via `bash`/`start_process`; re-check `git_diff` to review exactly what changed.
6. Commit only when the user asks. Use `bash` with explicit `git add <paths>` (never `git add -A` blindly), a clear message, and never force-push or `reset --hard` without explicit instruction.
7. Report: files changed, test results, and the diff summary — quote `git_diff --stat` output rather than paraphrasing.
