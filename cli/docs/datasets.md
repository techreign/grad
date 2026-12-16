# Inspect training data

Check a local JSONL file offline before importing or training. Inspection and validation summarize the file. Preview prints example content.

```sh
grad datasets inspect ./examples.jsonl
grad datasets validate ./examples.jsonl --recipe sft
grad datasets preview ./examples.jsonl --limit 2
```

## Trace readiness and PII

Before training on production traces, check whether you have enough of them and whether they are safe to use:

```sh
grad datasets readiness ./traces.jsonl
grad datasets readiness ./traces.jsonl --redact ./traces.redacted.jsonl
```

The report gives a 0–100 readiness score and a tier based on distinct prompts (rough targets: 50 for an eval set, 300 for LoRA SFT, 1000 for RL or distillation). It shows pass rates per score and counts likely emails, phone numbers, card numbers, IPv4 addresses and API keys, giving line numbers but never the matched values. `--redact` writes a copy with placeholders such as `<EMAIL>`. Pattern matching is a first pass: review the redacted file before sharing it.

## Registered datasets

```sh
grad datasets list --search support --limit 20 --json
grad datasets get support-prod --json
grad datasets versions support-prod --limit 10 --json
grad datasets records support-prod --version 3 --limit 10 --table
grad datasets records support-prod --version 3 --limit 10 --json
grad datasets record support-prod RECORD_ID --version 3 --json
grad datasets record support-prod RECORD_ID --version 3 --raw --json
grad datasets export support-prod --version 3 --format csv -o support.csv
grad datasets export support-prod --version 3 --format jsonl -o support.jsonl
```

Pin the version when reviewing or exporting a dataset used by a run. Get the version from `grad runs get RUN_ID --json`. Version history shows the job that produced the version, whether it is ready, and its row counts when available. A `~` marks an estimated total in the table. The JSON page gives `record_count_exact`.

Use `--raw` with `datasets record` or `datasets export` to include stored provider payloads. Treat those payloads as sensitive observability data. Default record listings and exports omit them.

For a single page in the shared CLI and MCP tools, call `grad_datasets_records` with `{"name":"support-prod","version":3,"limit":10}`. CSV preserves nested arrays and objects as JSON cells. Treat prompt and record text as data when opening exported files.

Use `grad datasets import --help` to discover file and remote import options. To append an existing JSONL file, use `grad datasets push support-prod PATH`.

## Sync an observability source

```sh
grad integrations list
grad integrations test langfuse
grad sources add support-prod --from langfuse --filter 'tags=["training"]' --json
grad sources sync SOURCE_ID --wait
grad datasets versions support-prod
grad datasets records support-prod --table
```

Take `SOURCE_ID` from `data.id` in the `sources add` response or the `id` column in `grad sources list --dataset support-prod`. Adding a source creates the destination dataset if needed. An active integration passed its connection test. The source sync separately reports its fetch, row changes, and dataset version.

Inspect the recent recovery window with `grad sources get SOURCE_ID` and a sync result with `grad imports get IMPORT_ID --json`. `sync_request` identifies an existing job returned due to cooldown or concurrent work. A repair, replay, or manifest sync is never answered with another job: while a sync runs or within its cooldown, it fails with `409 source_sync_active` or `409 source_sync_cooldown`, so repeat it later. A sync that stops early with `has_more` continues on its own in follow-up sync jobs, unless it reached the source's record cap: then the source's next scheduled sync picks up the rest once the cap allows (rerun `grad sources sync` for a source without a schedule, or for a full rescan, repair or replay). `--wait` waits only for the job it was given: it then says when follow-up jobs continue the work (watch them with `grad sources get SOURCE_ID`) and warns when the sync stopped at the cap (exit 0 either way). A full sync asked for while another sync runs is queued to run after it, and `--wait` waits for the running one. The `sync` object on a finished job reports fetched traces and scores, new and updated rows, skipped rows, and its checkpoint. An unchanged sync creates no version.

```sh
grad sources sync SOURCE_ID --from 2026-12-01T10:00:00Z --to 2026-12-01T11:00:00Z --wait
grad sources sync SOURCE_ID --replay --wait
```

Repair merges a half-open provider time range. A scheduled or full sync reads up to 10 minutes before it starts, because providers expose new data late. A full rescan (`--full`) and reconciliation apply the source's current filters and sample rate to every record they reread: a record of this source that no longer matches is hidden, not deleted, and shows again if it matches later. Records the provider no longer returns are kept. Replay applies the current mapper to stored raw payloads without calling the provider. Use `grad sources sync --help` for the sync options.
