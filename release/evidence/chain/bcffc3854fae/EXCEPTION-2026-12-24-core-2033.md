---
created: 2026-12-24
branch: feat/v60-lq-wp22h-exception-core-2033
author: Codex, recording the release owner's decision
status: owner exception granted for the three listed records only
---

# Chain evidence for Core #2033

On December 24 the owner granted a narrow exception for the two desktop status changes in
[Core #2033](https://github.com/CitrateNetwork/citrate-core/pull/2033) at
`d1a094ef180c57ae794374bf7fea7bad166a0fc6`. A failed peer count can be distinguished from
zero peers. A production pause can retain its reason through the retry countdown. Starting a
new session discards stale diagnostics. The changes leave production eligibility, retry timing,
consensus rules, node arguments, network settings and bundled node bytes unchanged.

The reference revision is citrate-chain `bcffc3854fae10b282088898933dc57961a3b53d`.
The [x86_64](agreement-x86_64.json) and [aarch64](agreement-aarch64.json) records identify
the same pin and consensus fingerprint. Both architectures passed the
[agreement run on the reviewed source](https://github.com/CitrateNetwork/citrate-core/actions/runs/51669217766).

## Scope

| Missing record | Reason for the exception |
| --- | --- |
| `source-fingerprint.json` | The base checker rejects the existing `paste` dependency in `third_party/plonky3/field/Cargo.toml`. Tool follow-up is [#1695](https://github.com/CitrateNetwork/citrate-core/issues/1695). |
| `bench.md` and `bench.json` | The historical ratchet records for the unchanged pin are absent. These desktop status changes introduce no new node revision to benchmark. |

The [chain check](https://github.com/CitrateNetwork/citrate-core/actions/runs/51669532738)
reports those three missing records. This decision leaves the independent consensus review,
both architecture checks and all other release checks in force. It does not apply to a new
node revision or any other change. The release lead must record how the exception is applied
and verify restoration of any temporary protection change. The earlier decisions for #1975
and #2012 remain separate.
