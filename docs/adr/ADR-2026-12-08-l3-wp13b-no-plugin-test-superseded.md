---
created: 2026-12-08
branch: feat/v60-l3-wp13b-os-notify
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L3 section L3-WP13, OS notifications part b)
---

# ADR 2026-12-08: the "no OS plugin" notification test superseded by the plugin mapping test

## Context

L3-WP13 part a shipped the notification core with no OS plugin. Its test
`this_build_cannot_show_os_notifications` (src-tauri/src/lanes/l3/notify_tests.rs) pinned that
state: `os_permission()` was always `Unsupported`, so `decide` always answered `Unsupported` and
nothing reached the OS. The test's own comment said part b replaces `os_permission` with the
plugin's state.

L3-WP13 part b (#1579) registers tauri-plugin-notification and reads the permission from it, so
the "always unsupported" behaviour the test pinned no longer exists by design.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down: the test is replaced in the same file, and part b adds tests for the
permission card, the clicked item and the plugin registration.

Removed test, and what replaces it:

- `this_build_cannot_show_os_notifications` is replaced by `os_permission_maps_the_plugin_state`.
  It asserts the mapping from the plugin's `PermissionState` (Granted, Denied, Prompt,
  PromptWithRationale) to `NotifyPermission`, with a prompt the OS has not shown yet mapped to
  `NotAsked` (never granted until the member allows), and keeps the `decide` assertion on a valid
  request.

## Consequences

A change that treats an unanswered OS prompt as granted fails the replacement test. Part a's
fail-closed property (nothing shows without a granted permission) is still checked through
`decide`.
