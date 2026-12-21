# Tasks

## 1. Preparation and implementation

- [ ] 1.1 Add failing cases for constant, missing, failed and recovered bounds, including one-sided and tuple limits.
- [ ] 1.2 Replace lossy comparisons and test adjacent values around ±2⁵³ and i64 endpoints in both request and report modes.

## 2. Integration and verification

- [ ] 2.1 Wire the shared resolver into change and check. Use a blocked actor and two clients to prove invalid queued jobs never reach the handler.
- [ ] 2.2 Exercise both C dispatch modes and document the new error behavior.
- [ ] 2.3 Verify the affected checks on Linux x86_64, Windows x86_64 and Windows i686, recording any platform-specific limitations.
