# Spec Delta

## MODIFIED Requirements

### Requirement: Slow clients
The library SHALL isolate slow clients with per-connection buffers. Above the configured limit (default 16 MiB), pause requests. Only unsolicited update overflow disconnects a client and logs its address. Stream one activation at a time in FIFO order with per-line MessageSent events and transmit counters. Encoded initial output SHALL stay within the limit plus one in-flight record, excluding retained cache references.

#### Scenario: Stuck client does not delay others
- **WHEN** one activated client stops reading while `t1:value` is pushed 100 times per second, and a second activated client sends `change t1:target 5`
- **THEN** the second client keeps receiving every update without added delay and gets its `changed t1:target` reply

#### Scenario: Stuck client is disconnected
- **WHEN** updates for the stuck client push its buffered outgoing data beyond the node's limit
- **THEN** the node closes that connection, logs it with the client address, and frees its buffered data

#### Scenario: Large reply while updates are queued
- **WHEN** an activated client with updates already buffered calls a command whose result is 50 MiB, and keeps reading normally
- **THEN** it receives the queued updates and the complete `done` reply, and the connection stays open

#### Scenario: Requests without reading replies
- **WHEN** a client that has not activated updates sends `read` requests in a loop without reading any replies
- **THEN** once its buffer exceeds the limit the node stops reading its requests, the node's memory for that client stays near the limit, the connection stays open, and other clients are unaffected

#### Scenario: Backpressure is lifted
- **WHEN** that client starts reading again
- **THEN** it receives all buffered replies in order and the node resumes processing its remaining requests

#### Scenario: Reconnect after disconnect
- **WHEN** the disconnected client reconnects and sends `activate`
- **THEN** it receives the current value of every parameter as initial updates, followed by `active`

#### Scenario: Configured limit
- **WHEN** a node is configured with an outgoing limit of 1 MiB and an activated client stops reading
- **THEN** the connection is closed once updates push about 1 MiB of buffered data for it, not at the default 16 MiB

#### Scenario: Large describe reply is not a slow client
- **WHEN** a client requests `describe` for a node whose structure report is 2 MiB and reads it normally
- **THEN** the reply is delivered completely and the connection stays open

#### Scenario: Oversized activation
- **WHEN** a snapshot and one of its records exceed the budget and the client continues reading
- **THEN** the complete initial reports and active arrive without a snapshot-induced disconnect and a repeated activation waits for completion

#### Scenario: Publication during delivery
- **WHEN** a push within the live budget occurs after capture while the snapshot writer stalls
- **THEN** other clients progress and the activating client receives the push after active

#### Scenario: Cancelled snapshot
- **WHEN** the connection closes during delivery
- **THEN** the writer releases retained entries and stops reporting unsent lines
