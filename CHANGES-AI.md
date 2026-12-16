# CHANGES-AI: trace readiness and PII redaction

The two top questions in the HN thread were *"How many traces do I need?"* and
*"How are you doing the anonymization?"*. This remix adds one offline command
that answers both for your own data before you train on it.

## What changed

- **New `grad datasets readiness FILE [--redact OUT]`**
  (`cli/src/commands/data/readiness.rs`):
  - **Readiness score (0–100) and tier.** The score is 60 points for volume,
    20 for outcome signal and 20 for privacy. The tier depends on *distinct
    prompts*: `collecting` → `eval-ready` (50) → `sft-ready` (300) →
    `rl-ready` (1000). These thresholds are rough heuristics, not guarantees.
  - **Score signal.** For each `scores` key it shows the mean and pass rate,
    and warns when everything passes or everything fails, because RL, DPO and
    filtering need both.
  - **PII and secret scan.** Finds emails, phone numbers, card numbers (checked
    with the Luhn algorithm), public IPv4 addresses and common API-key prefixes
    (`sk-`, `ghp_`, `AKIA`, `xoxb-`, …). It reports counts and line numbers but
    never the matched values. No new dependencies.
  - **`--redact OUT`** writes a copy with typed placeholders (`<EMAIL>`,
    `<PHONE>`, …) in every string field. It writes to a temp file first and
    renames it into place, refusing to overwrite the input.
  - **Next steps** list (collect N more prompts, dedupe for SFT, add failures, redact).
  - `--json` returns the whole report for CI checks.
- Wired into the clap CLI, dispatch and telemetry. Documented in
  `cli/docs/datasets.md` and noted in `CHANGELOG.md`.
- Tests: 3 unit tests for the scanner and redaction, plus 1 integration test in
  `cli/tests/dataset_local.rs` (report shape, PII never echoed, the redacted
  file still validates, and writing over the input is refused).

## Try it

```sh
cargo build -p grad-cli
./target/debug/grad datasets readiness examples/support_traces.jsonl
./target/debug/grad datasets readiness my_traces.jsonl --redact my_traces.clean.jsonl --json
```

On the bundled `examples/support_traces.jsonl` it reports 53/100
(`collecting`): 48 distinct prompts, 2 short of `eval-ready`, with an 82%
pass rate on `resolved`.

## Notes

- **Windows:** debug builds of `grad` overflow the 1 MB main-thread stack even
  for `grad --version`. This happens without this change too. To run locally,
  use `RUSTFLAGS="-C link-arg=/STACK:8388608"`.
- Regex-free pattern matching is a first pass. It won't catch names or street
  addresses. Review redacted output before sharing it.
