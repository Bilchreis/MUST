# Tasks

## 1. Implementation

- [x] 1.1 Refactor .github/workflows/ci.yml and release.yml. Test success, failure and skipped prerequisites, exact SHA selection, cache settings and artifact handoff.
- [x] 1.2 Audit pages.yml, .cargo/config.toml and xtask/src/main.rs. Run `cargo xtask dist` and `cargo xtask check` and confirm a stale manifest fails in a disposable copy without changing Cargo.lock.
- [x] 1.3 Constrain both pip installs, run `python -m pip check`, and exercise delayed startup and early process exit with captured diagnostics.

## 2. Verification and documentation

- [ ] 2.1 Run `actionlint` and workflow_dispatch rehearsals with passing and failing gates and no publishing permission. Verify all three targets and absence of duplicate tag CI.
- [x] 2.2 Update docs/releasing.md and .claude/skills/release-tag/SKILL.md with the gate, rehearsal and dependency refresh procedure.
