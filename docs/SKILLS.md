# Skills

Skills are **instruction packs** an agent follows for a class of tasks —
knowledge + procedure, loaded on demand and executed through the normal
tools with normal scopes. They are the bridge's native equivalent of
coding-agent "skills": text the operator installs, not code the bridge runs.

## Format

```
<skills_dir>/
  my-skill/
    SKILL.md
```

`SKILL.md` may start with simple frontmatter:

```markdown
---
name: my-skill
description: One line the agent uses to decide when to load this skill
---
# Instructions
Step-by-step procedure...
```

Default skills dir: `<config dir>/skills` (override with `skills_dir`).
`skills_enabled=false` disables the tools; both default to on/standard.
The `doctor` tool reports the skills check like any other subsystem.

## Tools

- `skills_list` — names, descriptions, paths of available skills.
- `skill_read` — full text of one skill (capped at `tool_output_cap_chars`).

Both are `read`-scope: a read-only token can list and read skills, which
is why secrets must never live in SKILL.md files (see Safety).

Workflow: `skills_list` → pick by description → `skill_read` → follow the
instructions with normal tools (git, web, media, todo, …). Skills never
execute code by themselves; the agent remains responsible for staying
inside tool scopes and safety rules.

## Included examples

`examples/skills/` — copy into your skills dir:

```bash
mkdir -p ~/.arena-bridge-v2/skills
cp -r examples/skills/* ~/.arena-bridge-v2/skills/
```

- `git-workflow` — status/diff/test/commit discipline
- `web-research` — fetching, verifying, citing sources
- `video-editing` — probe/thumbnail/convert workflow with the media tools
- `social-and-osint-safety` — guardrails for public-info research and
  social posting connectors

The Android upgrade script (`upgrade-phone.sh`) installs these for you if
they are not already present.

## Safety

Skills are operator-installed text. Only install packs you trust — a skill
can talk an agent into any *allowed* tool call, so review them like code.
Keep secrets out of SKILL.md files (they are readable by read-only tokens).
