# Pre-flight scan, Phase 6

Owner approved the plan on 2026-12-22 with option A everywhere (D1-D10).

## Pairs that share a file or interface

| Tasks | Produces / consumes | Finding |
|---|---|---|
| 2-3 | claim/insert idempotency record | Agree. Claim is the first lock of the transaction on both sides. |
| 2-5 | CostCorrection, signed amount, layer_last_moved, layers_raised_on | Agree. |
| 3-4 | Idempotency-Key, 409 idempotency_key_reused | Agree. |
| 3-5 | Actor, Posted; the OpenAPI walk covers the new route | Agree. |
| 4-13 | DraftKey kept with the form | Agree. 13 extends 4's lifetime, so clearing rules must stay in one place. |
| 5-6 | POST /opening/cost-corrections | Agree. |
| 7-8 | LoginLimiter per-address limit reused for setup codes | check/record take a username. Ruling R1. |
| 7-10 | GRIDFLOW_TRUSTED_PROXIES = compose subnet | Agree. |
| 8-10 | Setup code in the log; smoke test reads it | Agree. |
| 9-10 | healthcheck, SIGTERM | Agree. |
| 11-16/17/18 | --self-check, icon, About | Agree. |
| 14-15 | UpdateOffer, SignedSource | Agree. |
| 14-19 | feed file name, minisign signature | Agree; 19 step 4 proves it. |
| 14-20 | HTTPS only vs a local HTTPS server with a test certificate | Ruling R2. |
| 16/17/18-19 | build scripts; temporary PR jobs | Ruling R3. |
| 20-21 | versions 0.3.0-test.N while the workspace is 0.2.0 until 21 | Ruling R4. |

## Each task against itself

| Task | Finding |
|---|---|
| 1 | Consistent. |
| 2 | Consistent. `lock` semantics need a PostgreSQL-only test, which it has. |
| 3 | Consistent. |
| 4-6 | Consistent. |
| 7 | Consistent. |
| 8 | Every existing test or script that starts the binary against an empty database needs the code. Expected fallout, not a conflict. |
| 9 | Needs `rcgen` as a dev-dependency and the tower-http compression feature; both named in the plan. |
| 10-13 | Consistent. |
| 14 | Key absent until the owner adds it: build.rs must accept a missing file (updates off). |
| 15-21 | Consistent apart from the rulings. |

## Rulings

- Ruling R1: Task 7 gives the limiter an address-only path for setup codes (Task 8), without a fake username. Why: a fake username would share the 50-per-user limit. Cost if wrong: small refactor.
- Ruling R2: builds made with GRIDFLOW_UPDATE_KEY_FILE may trust one extra root certificate given at build time; release builds cannot. HTTPS stays mandatory. Why: spec 12.1 and plan "HTTPS only". Cost if wrong: test-only code changes.
- Ruling R3: Tasks 16-18 prove themselves with a pull-request workflow that Task 19 absorbs into release.yml. Implementers do not push; the controller opens the PR and relays CI results. Cost if wrong: none for users.
- Ruling R4: test builds get their version by building from a temporary copy of the manifest version, never by committing 0.3.0 before Task 21. Cost if wrong: script change.
