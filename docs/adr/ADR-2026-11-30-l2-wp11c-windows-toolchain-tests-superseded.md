---
created: 2026-11-30
branch: feat/v60-l2-wp11c-windows-toolchain
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L2_HIC_SANDBOX_DEPLOY.md WP11c)
---

# ADR 2026-11-30: the 0.5.0 "Windows is not supported" toolchain tests, superseded by L2-WP11c

## Context

In 0.5.0 Core looked for the Unix program names in Unix folders, so it could not find the contract
toolchain on Windows, and the app said so with one sentence (`WINDOWS_UNSUPPORTED`) instead of
install commands. Three tests pinned that sentence. L2-WP11c step 2 replaces it with per-tool
truth: Windows install lines for forge, slither, medusa and solc, and Aderyn reported as having no
Windows build (its 40204 gate item stays NOT READY on Windows).

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down: the PR adds more tests than it renames.

Removed (renamed) tests, and what replaces each. Each removed name is written on one line, exactly
as the test declares it, because `lq / ratchet` matches the name verbatim:

1. In `src/agent/toolchainGuidance.test.ts`, removed:
   - Windows: says plainly that 0.5.0 does not support it (no commands that cannot work)

   Replaced by `windows_guidance_names_each_tool_truthfully` (each missing tool gets its Windows
   command, Aderyn is never a step, the advice says the gate stays NOT READY), plus two Windows
   cases (every other tool found still names Aderyn; the refusal message carries no macOS or Linux
   command).

2. In `src/agent/toolchainGuidance.test.ts`, removed:
   - offers nothing when every tool is already found, and keeps the Windows answer

   Renamed "offers nothing when every tool is already found, and no store install on Windows yet
   (WP18/19)": the same macOS and off cases, and on Windows the advice with an offer equals the
   advice without one.

3. In `src/shell/toolchainCard.render.test.tsx`, removed:
   - says Windows is not supported in 0.5.0 instead of listing commands

   Replaced by "on Windows lists a Windows command per installable tool and says Aderyn has no
   Windows build" (exact lines per tool, no Aderyn install line, no `brew install`, the Aderyn row
   reads "no Windows build (its gate item fails)").

The old names would now state something false (Windows is supported, per tool), so the names
change rather than keeping the assertions under a misleading name. No assertion is weakened: each
replacement pins more of the Windows output than the test it replaces.

## Consequences

`lq / ratchet` reads the `ratchet-adr` label and this path written in the PR body. Aderyn on
Windows stays a gate failure until owner Q-5 decides WSL or "publish from macOS/Linux".
