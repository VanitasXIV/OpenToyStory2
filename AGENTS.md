# Agent instructions

## Scope and precedence
Applies to every agent working in this repository, regardless of provider. Read docs/developing.md (status, known issues, ground rules) first; preserve the clean-room boundary and user-owned runtime assets. User instructions and platform constraints take precedence. Preserve unrelated changes. Do not commit or push unless requested.

## Cost-conscious working mode
- Start with a short scope, milestones, risks and observable completion criteria. Continue authorized work without routine approval stops; ask only for missing decisions or genuine blockers.
- Work directly for small or tightly coupled changes. Delegation is optional, not a requirement for each milestone: its briefing and review cost must be justified.
- Default to one helper at a time. Parallel helpers require explicit authorization and independent scopes without competing writes.
- Choose the least expensive AVAILABLE model capable of the task. Use the capability tiers below, not hard-coded vendor names or assumed prices. If selection is unavailable, do the work directly or disclose the limitation; never claim a cheaper model was selected.

| Tier | Appropriate tasks | Limits / escalation trigger |
| --- | --- | --- |
| Fast / economical | Targeted file or symbol lookup, bounded inventories, formatting, simple documented edits, running prescribed checks | Do not assign uncertain physics, rendering, binary interpretation or architecture; escalate ambiguous evidence |
| Standard / balanced | Normal Rust implementation, focused multi-file fixes, regression tests, reproducible routine debugging | Escalate when a focused attempt reveals unclear behavior, cross-system causes or conflicting evidence |
| Advanced reasoning | Difficult collision/rendering/boss debugging, interpretation of original routines, uncertain specifications, architectural decisions | Narrow the investigation first; return implementation to standard tier once the cause and acceptance criteria are known |

Examples of vendor labels are not binding: Anthropic's Haiku/Sonnet/Opus traditionally express these broad tiers; other providers may expose fast/balanced/advanced variants or reasoning settings. Determine actual available capabilities and cost from the host configuration; model names alone do not prove suitability. Do not spend tool calls researching prices for each helper.

## Helper contract
Give each helper the objective, exact input files or excerpts, allowed write scope, constraints, expected output, test command and completion criteria. Prefer fresh bounded context over a full conversation copy. Helpers must not spawn further helpers, commit, push, change unrelated files or weaken tests to obtain a pass.
Require a short return: findings and evidence, changed files, checks and results, assumptions, blockers and next step. Record the model/tier actually used and relevant files consulted once in the milestone log, not every read operation.
After a failed approach, diagnose and change strategy; do not repeat an unchanged attempt. Escalate capability when reasoning is the bottleneck, not when data, permissions or tools are missing.

## Evidence and project continuity
- Use targeted searches and excerpts; do not reread unchanged files or dump decompiler output into context. Original binaries and decompiled sources stay private and outside tracked code.
- For behavior fixes, establish the original behavior and a reproducible failure first. Treat prior agents' claims as evidence to verify, not authority.
- Run the smallest meaningful check, then the affected integration checks. The main agent reviews helper diffs and independently verifies consequential results; avoid rerunning expensive identical suites without a reason.
- Simulation tests do not constitute playtesting. Inspect rendered screenshots before claiming visual correctness. Record actual commands, results, failures and untested behavior; never count skipped game-data tests as coverage.
- Preserve Level 01's user-approved behavior; use its attic see-saw as a regression reference.
- docs/developing.md is the one record of the project's state: status, known issues, deviations. Keep it current instead of adding status files; history belongs in git commit messages.
- Update records at milestones and before stopping. Use automatic context compaction with these records as the recovery point.
- Final reports state changes, evidence, limitations, outstanding work and where to resume. Do not claim all levels are complete merely because their scripts compile.

## Working rules
These come from the project retrospective (Dec 2026). Each one is a default, and each comes with its reason, so that you can tell when it should give way.

**How the rules apply**
- The owner's most recent clear intent wins over an older rule. For example, "test the launch" means you do launch the app.
- Some rules can't be bent by a later request: the clean-room boundary, no game data or personal details in the repository, never push to `main`, and no unrequested clutter in the repository.
- If a rule and a request conflict and the outcome could be a problem, ask before acting. If it's low-risk, go ahead and say which rule you bent and why.

**Scope**
- Acting on your own covers *how* to do a task, not *what* the task is.
- If a request can be read two ways, state your reading in your first line.
- Ask before you:
  - invent behaviour the original doesn't have;
  - add a dependency;
  - change a default that users will see;
  - pick up items from the docs that the owner didn't raise in this request.
- Anything the owner has signed off (a level, a view, an asset, an audio mix) is frozen unless the request is about it.

**Claims**
- A report's headline says either "fixed, verified by <test/shot/replay>" or "changed, not verified". Never just "fixed".
- "The original does X" is a hypothesis until you cite the routine address. Mark reverse-engineered values as confirmed or tentative.
- If the owner says something still looks wrong, check animation, timing and initial state before defending the port as faithful.

**Fixes**
- Write a regression test that fails on the old code.
- Cover the whole class of bug (every mover, every blended mesh, every level), not only the reported instance.
- Tests drive input where they can, rather than setting state directly.

**Deviations**
- Stay faithful to the PC original by default. The owner may ask for deviations; record each one under Deviations in docs/developing.md.
- When the owner has recorded footage of the original in `local/reference/`, compare your `--shot` renders with it before reporting visual or animation work.

**Git**
- Stage files by name only; never `git add -A` or `git add .`.
- Check `git status` for untracked files before every commit.
- Commit and push are separate steps, each done only when asked.
- Never run `cargo fmt` over the workspace.
- Commit messages go through a file (`git commit -F`), because PowerShell breaks multi-line `-m`.

**Builds**
- Build and test with `--target-dir target/claude`.
- `target/release` is the owner's playable build. A running launcher or viewer locks it, and rebuilding it from another branch breaks it. Rebuild it only when asked.

**Shell**
- Never pipe a script into `python -`, and never use a bare `cat >` or any other command that reads stdin: these hang here.
- Write scripts to files and run them.
- Use exact-match edits for multi-line changes, not sed or line numbers.
- Use `ffmpeg -nostdin` in loops.

**Parallel work**
- Each parallel helper gets its own git worktree, and it reports the model it used and its progress.
- Commit or hand back finished work. Never leave half-written edits in a shared tree.

**Visual work**
- For icons, thumbnails, poses and shots, show one preview, or ask for a reference, before rebuilding or producing variants.
