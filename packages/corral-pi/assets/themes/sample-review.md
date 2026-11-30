## Review: retry budget for queue workers

Decision: keep the retry budget at three attempts and log each backoff.

Warning: `crates/corral-engine/src/queue.rs` still retries a cancelled task once; see the [retry notes](https://example.com/corral/retries).

| Check | Result |
| --- | --- |
| Unit tests | 42 passed |
| Lint | clean |

```rust
fn backoff(attempt: u32) -> Duration {
    // Capped by the caller.
    Duration::from_millis(250 * 2u64.pow(attempt))
}
```

> Blocker: none once the flaky timeout is quarantined.

Next step: land the fix and watch the retry rate for a day.
