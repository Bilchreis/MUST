# Design

## Context

The cache omits constants, queued work can outlive a limit update and f64 comparisons collapse adjacent large integers.

## Goals / Non-Goals

Enforce known limits on change and parameter check, including at handler dispatch. Compare transported integers exactly.

Preserve unseeded polling hosts, the public Rust DynLimits fields and the C ABI. A stricter policy for unavailable bounds requires a separate compatibility decision.

## Decisions

Resolve constant postfix parameters from the model. Read all remaining bounds under one cache guard per validation and release before any await. Validate the typed value again at actor entry. Apply existing writable and checkable checks first. A call can still wait in the C layer, for one that outlived its timeout or for a lock, so the C layer checks once more, through `Ctx::check_limits`: in callback mode as the last step before the application function is called, in polling mode under the lock that queues the request. A limit published after that check does not stop the call.

Polling C modules run concurrently and skip startup reads. A host may never publish a bound. Keep the existing fallback for missing or failed readings. Hosts must enforce hardware interlocks and coordinate in-flight changes, including between dispatch and getStoredCommand. No serialization or automatic hardware read is introduced.

Keep the public f64 DynLimits interface for callers with floating bounds. Add an exact typed validation path for integer and scaled postfix values including tuple endpoints. Compare static bounds as i64 and avoid rounding the integer operand even on the legacy path. Preserve report decoding. The JSON parser reads numbers with a fraction or exponent, and integers beyond 64 bits, as f64, so beyond 2^53 such a spelling (`9007199254740993.0`) is rounded before decoding. The rounded integer is what is checked and what the handler gets.

## Risks / Trade-offs

An unavailable bound offers no protection. Document the gap and test recovery. Rechecking cannot order concurrent handlers or undo a dispatched operation.
