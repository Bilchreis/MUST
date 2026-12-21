# Tasks

## 1. Preparation and implementation

- [ ] 1.1 Block startup reads and assert complete global and module snapshots including cached errors, constants and empty entries.
- [ ] 1.2 Implement ordered subscription capture, local ReadFailed reports and incremental writer delivery on both transports.

## 2. Integration and verification

- [ ] 2.1 Test a snapshot larger than the limit, an oversized single record, repeated activation, simultaneous pushes and cancellation using a stalled writer.
- [ ] 2.2 Document memory accounting and verify the C polling path needs no new hardware reads.
- [ ] 2.3 Verify the affected checks on Linux x86_64, Windows x86_64 and Windows i686, recording any platform-specific limitations.
