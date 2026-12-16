//! `grad models`, `grad datasets`, `grad import`, `grad imports`, `grad render`.

mod csv;
mod local;
mod readiness;

pub(crate) use local::read_records;

use grad_sdk::{
    recipes, Client, CreateOptions, DatasetDownloadOptions, DatasetExportFormat,
    FilterDatasetRequest, FilterDatasetRequestSample, HfColumnMapping, ImportFileOptions,
    ImportFilter, ImportJob, ImportSource, ImportSourceKind, ImportStatus, PushOptions, RecipeKind,
    RenderDatasetRequest, ScoreDatasetRequest, WaitOptions,
};
use grad_sdk::{CursorTrail, ListParams};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::eval::{load_rubric, wait_eval};
use super::{more_hint, on_interrupt, page, Ctx};
use crate::cli::{
    DatasetImportCmd, DatasetsCmd, ImportArgs, ImportWaitArgs, ImportsCmd, ModelsCmd, RenderArgs,
};
use crate::output::{bytes, join, thousands, usd, when, CliError, CliResult, Out, EXIT_NOT_FOUND};
use crate::tui::inline::{
    kv_lines, progress_bar, progress_fraction, sanitize_inline_text, spinner_enabled, Paint,
    Spinner,
};

/// `resolved>=0.8` -> ("resolved", ">=0.8"); the server validates the condition.
fn score_condition(spec: &str) -> CliResult<(String, Value)> {
    let at = spec
        .find(['>', '<', '=', '!'])
        .filter(|&i| i > 0)
        .ok_or_else(|| {
            CliError::usage(format!(
                "--score expects NAME<OP>VALUE such as resolved>=0.8, got '{}'",
                spec
            ))
        })?;
    Ok((
        spec[..at].trim().to_string(),
        Value::from(spec[at..].trim()),
    ))
}

/// `KEY=COLUMN` pairs for `grad datasets import hf --metadata-column`.
fn parse_metadata_columns(specs: &[String]) -> CliResult<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for spec in specs {
        let (k, v) = spec.split_once('=').ok_or_else(|| {
            CliError::usage(format!(
                "--metadata-column expects KEY=COLUMN, got '{}'",
                spec
            ))
        })?;
        let key = k.trim();
        let col = v.trim();
        if key.is_empty() || col.is_empty() {
            return Err(CliError::usage(format!(
                "--metadata-column expects non-empty KEY=COLUMN, got '{}'",
                spec
            )));
        }
        map.insert(key.to_string(), col.to_string());
    }
    Ok(map)
}

/// `KEY=VALUE`; true/false and numbers match as such.
fn metadata_match(spec: &str) -> CliResult<(String, Value)> {
    let (k, v) = spec
        .split_once('=')
        .ok_or_else(|| CliError::usage(format!("--metadata expects KEY=VALUE, got '{}'", spec)))?;
    let value = serde_json::from_str::<Value>(v)
        .ok()
        .filter(|x| x.is_number() || x.is_boolean())
        .unwrap_or_else(|| Value::from(v));
    Ok((k.trim().to_string(), value))
}

fn display_recipe(kind: &RecipeKind) -> &str {
    match kind {
        RecipeKind::Decision => "decision-model",
        RecipeKind::Reward => "reward-model",
        other => other.as_str(),
    }
}

fn format_recipes(recipes: &[RecipeKind]) -> String {
    recipes
        .iter()
        .map(display_recipe)
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_lr(v: f64) -> String {
    if v != 0.0 && (v.abs() < 1e-3 || v.abs() >= 1e4) {
        let s = format!("{:.2e}", v);
        if let Some((mantissa, exp)) = s.split_once('e') {
            let trimmed = mantissa.trim_end_matches('0').trim_end_matches('.');
            return format!("{}e{}", trimmed, exp);
        }
        s
    } else {
        format!("{}", v)
    }
}

fn format_calibrated_lrs(lrs: &BTreeMap<String, f64>) -> String {
    if lrs.is_empty() {
        return "-".into();
    }
    lrs.iter()
        .map(|(k, v)| format!("{}={}", k, format_lr(*v)))
        .collect::<Vec<_>>()
        .join(", ")
}

pub async fn models(ctx: &Ctx, action: ModelsCmd) -> CliResult {
    let c = ctx.client().await?;
    match action {
        ModelsCmd::List { recipe } => {
            let mut models = c.models().list().await?;
            if let Some(r) = recipe {
                let kind = recipes::parse_kind(&r).ok_or_else(|| {
                    CliError::usage(format!(
                        "unknown recipe '{}'; expected one of {}",
                        r,
                        recipes::RECIPE_NAMES
                    ))
                })?;
                models.retain(|m| m.recipes.contains(&kind));
            }
            ctx.out.table(
                &[
                    "id",
                    "family",
                    "modalities",
                    "adapters",
                    "recipes",
                    "context",
                    "$/1M tokens",
                ],
                models
                    .iter()
                    .map(|m| {
                        let mods = if m.modalities.is_empty() {
                            "text".to_string()
                        } else {
                            join(&m.modalities)
                        };
                        vec![
                            m.id.clone(),
                            m.family.to_string(),
                            mods,
                            join(&m.adapters),
                            format_recipes(&m.recipes),
                            thousands(m.max_context_tokens),
                            format!("{:.2}", m.price_per_million_tokens_usd),
                        ]
                    })
                    .collect(),
            );
            ctx.out.done(&models)
        }
        ModelsCmd::Get { model } => {
            let m = c.models().get(&model).await?;
            let mods = if m.modalities.is_empty() {
                "text".to_string()
            } else {
                join(&m.modalities)
            };
            let min_gpu = m
                .min_gpu_memory_gb
                .map(|gb| format!("{:.0} GB", gb))
                .unwrap_or_else(|| "-".into());
            let template_rev = if m.template_revision.is_empty() {
                "-".to_string()
            } else {
                m.template_revision.clone()
            };
            ctx.out.kv(&[
                ("id", m.id.clone()),
                ("family", m.family.to_string()),
                ("modalities", mods),
                ("adapters", join(&m.adapters)),
                ("recipes", format_recipes(&m.recipes)),
                ("context", thousands(m.max_context_tokens)),
                ("template revision", template_rev),
                ("min GPU memory", min_gpu),
                ("calibrated LRs", format_calibrated_lrs(&m.calibrated_lrs)),
                (
                    "$/1M tokens",
                    format!("{:.2}", m.price_per_million_tokens_usd),
                ),
            ]);
            ctx.out.done(&m)
        }
    }
}

pub async fn render(ctx: &Ctx, a: RenderArgs) -> CliResult {
    let c = ctx.client().await?;
    if !(1..=20).contains(&a.limit) {
        return Err(CliError::usage("--limit must be between 1 and 20"));
    }
    let res = c
        .datasets()
        .render(
            &a.name,
            &RenderDatasetRequest {
                model: a.model.clone(),
                train_on: a.train_on.as_deref().map(Into::into),
                thinking: a.thinking.as_deref().map(Into::into),
                preserve_thinking: a.preserve_thinking.then_some(true),
                limit: Some(a.limit),
            },
        )
        .await?;
    let out = &ctx.out;
    out.line(format!(
        "Dataset {} rendered with {} (template {}, token counts {})",
        res.dataset, res.model, res.template_revision, res.token_counts
    ));
    for ex in &res.examples {
        out.line("");
        out.line(format!(
            "── record {}: {} tokens, {} trained ({:.0}%)",
            ex.record_id,
            ex.total_tokens,
            ex.trained_tokens,
            ex.trained_fraction * 100.0
        ));
        for span in &ex.spans {
            let marker = if span.trained { "TRAIN" } else { "     " };
            for line in span.text.lines() {
                out.line(format!("{} │ {}", marker, line));
            }
        }
    }
    out.done(&res)
}

fn print_dataset(out: &Out, d: &grad_sdk::Dataset) {
    let mut fields = vec![
        ("name", d.name.clone()),
        ("id", d.id.clone()),
        ("version", d.version.to_string()),
        ("ready version", d.ready_version.to_string()),
        ("records", thousands(d.record_count)),
        ("created", when(&d.created_at)),
        ("updated", when(&d.updated_at)),
    ];
    if let Some(benchmark) = d.metadata.get("benchmark").and_then(|b| b["name"].as_str()) {
        fields.push(("benchmark", benchmark.to_string()));
    }
    if let Some(source) = d.metadata.get("view").and_then(|v| v["source"].as_str()) {
        fields.push(("view of", source.to_string()));
    }
    out.kv(&fields);
    if d.version > d.ready_version {
        out.line("The latest version is still merging. Record reads default to the ready version.");
    }
    out.line("");
    out.line(format!("grad datasets versions {}", d.name));
    out.line(format!(
        "grad datasets records {} --table --limit 20",
        d.name
    ));
    out.line(format!(
        "grad datasets record {} RECORD_ID --version {} --json",
        d.name, d.ready_version
    ));
    out.line(format!("grad datasets export {} --format csv", d.name));
    out.line(format!("grad sources list --dataset {}", d.name));
    out.line(format!("grad datasets imports list --dataset {}", d.name));
}

fn table_text(text: Option<&str>) -> String {
    let Some(text) = text.filter(|text| !text.is_empty()) else {
        return "-".into();
    };
    let mut chars = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch });
    let mut preview: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() {
        preview.push('…');
    }
    preview
}

async fn inspect_record(
    ctx: &Ctx,
    name: &str,
    id: &str,
    version: Option<u64>,
    raw: bool,
) -> CliResult {
    let c = ctx.client().await?;
    let datasets = c.datasets();
    let mut res = datasets.record(name, id, version, raw).await?;
    // An older server ignores `id` and pages from the start: scan its pages.
    let mut trail = CursorTrail::new(format!("GET /v1/datasets/{name}/records"));
    let mut params = ListParams::default();
    loop {
        if let Some(record) = res.data.iter().find(|r| r.id.as_deref() == Some(id)) {
            ctx.out
                .line(format!("{} · version {}", res.dataset, res.version));
            ctx.out.line(format!("{:#}", json!(record)));
            return ctx.out.done(&json!({
                "dataset": res.dataset, "version": res.version, "record": record,
            }));
        }
        params.cursor = trail.advance(
            params.cursor.as_deref(),
            res.data.len(),
            res.next_cursor.as_deref(),
        )?;
        if params.cursor.is_none() {
            return Err(CliError::new(
                EXIT_NOT_FOUND,
                "record_not_found",
                format!(
                    "no record '{id}' in dataset '{}' version {}",
                    res.dataset, res.version
                ),
            ));
        }
        res = datasets
            .records_with_raw(name, Some(res.version as u64), &params, raw)
            .await?;
    }
}

pub async fn datasets(ctx: &Ctx, action: DatasetsCmd) -> CliResult {
    let out = &ctx.out;
    match action {
        DatasetsCmd::View { name, open } => {
            let c = ctx.client().await?;
            crate::commands::ui::view_dataset(ctx, &c, &name, &open).await
        }
        DatasetsCmd::List { search, page: p } => {
            let c = ctx.client().await?;
            let res = c.datasets().list(search.as_deref(), &page(&p)).await?;
            out.table(
                &["name", "version", "records", "updated"],
                res.data
                    .iter()
                    .map(|d| {
                        vec![
                            d.name.clone(),
                            d.version.to_string(),
                            thousands(d.record_count),
                            when(&d.updated_at),
                        ]
                    })
                    .collect(),
            );
            more_hint(
                out,
                "/v1/datasets",
                &p,
                res.data.len(),
                res.next_cursor.as_deref(),
            )?;
            out.done(&res)
        }
        DatasetsCmd::Inspect { input } if local::is_path(&input) => {
            local::inspect(out, input.as_ref())
        }
        DatasetsCmd::Validate {
            file,
            recipe,
            model,
        } => local::validate(out, &file, recipe.as_deref(), model.as_deref()),
        DatasetsCmd::Preview {
            file,
            recipe,
            model,
            limit,
        } => local::preview(out, &file, &recipe, model.as_deref(), limit as usize),
        DatasetsCmd::Readiness { file, redact } => {
            readiness::readiness(out, &file, redact.as_deref())
        }
        DatasetsCmd::Get { name } | DatasetsCmd::Inspect { input: name } => {
            let c = ctx.client().await?;
            let d = c.datasets().get(&name).await?;
            print_dataset(out, &d);
            out.done(&d)
        }
        DatasetsCmd::Versions { name, page: p } => {
            let c = ctx.client().await?;
            let res = c.datasets().versions(&name, &page(&p)).await?;
            let count = |n: Option<i64>| n.map(thousands).unwrap_or_else(|| "-".into());
            out.table(
                &[
                    "version", "state", "records", "kind", "new", "updated", "job", "created",
                ],
                res.data
                    .iter()
                    .map(|v| {
                        let mut records = count(v.record_count);
                        if v.record_count.is_some() && !v.record_count_exact {
                            records.insert(0, '~');
                        }
                        let kind = match &v.provider {
                            Some(provider) => format!("{provider} {}", v.kind),
                            None => v.kind.to_string(),
                        };
                        vec![
                            v.version.to_string(),
                            v.state.to_string(),
                            records,
                            kind,
                            count(v.counts.as_ref().and_then(|c| c.new_rows)),
                            count(v.counts.as_ref().and_then(|c| c.updated_rows)),
                            v.job_id
                                .clone()
                                .or_else(|| v.eval_id.clone())
                                .unwrap_or_else(|| "-".into()),
                            when(&v.created_at),
                        ]
                    })
                    .collect(),
            );
            more_hint(
                out,
                &format!("/v1/datasets/{name}/versions"),
                &p,
                res.data.len(),
                res.next_cursor.as_deref(),
            )?;
            out.done(&res)
        }
        DatasetsCmd::Create { name } => {
            let c = ctx.client().await?;
            let d = c.datasets().create(&name, None).await?;
            out.line(format!("✓ Created dataset {}", d.name));
            out.done(&d)
        }
        DatasetsCmd::Delete { name } => {
            let c = ctx.client().await?;
            c.datasets().delete(&name).await?;
            out.line(format!("✓ Deleted dataset {}", name));
            out.done(&serde_json::json!({ "name": name, "deleted": true }))
        }
        DatasetsCmd::Push {
            name,
            file,
            batch_size,
        } => {
            let c = ctx.client().await?;
            if batch_size == 0 || batch_size > 50_000 {
                return Err(CliError::usage("--batch-size must be between 1 and 50000"));
            }
            let opts = PushOptions {
                batch_records: batch_size,
                ..Default::default()
            };
            let json_mode = out.json;
            let d = c
                .datasets()
                .push_file(&name, &file, &opts, |p| {
                    if !json_mode {
                        eprintln!(
                            "  pushed {} records ({} batches)",
                            thousands(p.records_sent as i64),
                            p.batches_sent
                        );
                    }
                })
                .await?;
            out.line(format!(
                "✓ Dataset {}: {} records (version {})",
                d.name,
                thousands(d.record_count),
                d.version
            ));
            out.done(&d)
        }
        DatasetsCmd::Records {
            name,
            version,
            table,
            page: p,
        } => {
            let c = ctx.client().await?;
            let res = c.datasets().records(&name, version, &page(&p)).await?;
            more_hint(
                out,
                &format!("/v1/datasets/{}/records", name),
                &p,
                res.data.len(),
                res.next_cursor.as_deref(),
            )?;
            if !out.json {
                if table {
                    if res.data.is_empty() {
                        out.line(if res.total == 0 {
                            "No records in this version."
                        } else {
                            "No records on this page."
                        });
                    } else {
                        out.table(
                            &["id", "source", "role", "scores"],
                            res.data
                                .iter()
                                .map(|record| {
                                    let scores = record.scores.as_ref().map(|scores| {
                                        scores
                                            .iter()
                                            .map(|(name, score)| format!("{name}={score}"))
                                            .collect::<Vec<_>>()
                                            .join(", ")
                                    });
                                    let source =
                                        record.source.as_deref().filter(|s| !s.is_empty()).or_else(
                                            || {
                                                record
                                                    .metadata
                                                    .as_ref()
                                                    .and_then(|meta| meta.get("source"))
                                                    .and_then(|value| value.as_str())
                                                    .filter(|s| !s.is_empty())
                                            },
                                        );
                                    vec![
                                        record
                                            .id
                                            .as_ref()
                                            .map(|id| {
                                                if id.chars().any(char::is_control) {
                                                    json!(id).to_string()
                                                } else {
                                                    id.clone()
                                                }
                                            })
                                            .unwrap_or_else(|| "-".into()),
                                        table_text(source),
                                        table_text(record.role.as_ref().map(|role| role.as_str())),
                                        table_text(scores.as_deref()),
                                    ]
                                })
                                .collect(),
                        );
                        out.note(format!(
                            "detail: grad datasets record {name} RECORD_ID --version {} --json",
                            res.version
                        ));
                    }
                } else {
                    for r in &res.data {
                        out.line(serde_json::to_string(r).unwrap_or_default());
                    }
                }
                out.note(format!(
                    "{} of {} records (version {})",
                    res.data.len(),
                    thousands(res.total),
                    res.version
                ));
            }
            out.done(&res)
        }
        DatasetsCmd::Record {
            name,
            id,
            version,
            raw,
        } => inspect_record(ctx, &name, &id, version, raw).await,
        DatasetsCmd::Render(a) => render(ctx, a).await,
        DatasetsCmd::Score {
            dataset,
            rubric,
            version,
            name,
            limit,
            wait,
            timeout,
            idempotency_key,
        } => {
            let req = ScoreDatasetRequest {
                rubric: load_rubric(&rubric)?,
                version,
                name,
                limit,
            };
            let c = ctx.client().await?;
            let job = c
                .datasets()
                .score(&dataset, &req, &CreateOptions { idempotency_key })
                .await?;
            if !wait {
                out.line(format!(
                    "✓ Queued scoring job {} for dataset {}",
                    job.id, dataset
                ));
                out.line(format!("  Check it with: grad evals get {}", job.id));
                return out.done(&job);
            }
            let job = wait_eval(ctx, &c, &job.id, timeout).await?;
            let d = c.datasets().get(&dataset).await?;
            out.line(format!(
                "✓ Scored dataset {}: scores in version {} · cost {}",
                d.name,
                job.scored_dataset_version.unwrap_or(d.version),
                usd(job.total_cost_usd)
            ));
            out.done(&job)
        }
        DatasetsCmd::Filter {
            dataset,
            scores,
            metadata,
            created_after,
            created_before,
            ids,
            version,
            name,
            sample,
            seed,
        } => {
            let scores = scores
                .iter()
                .map(|s| score_condition(s))
                .collect::<CliResult<BTreeMap<_, _>>>()?;
            let metadata = metadata
                .iter()
                .map(|s| metadata_match(s))
                .collect::<CliResult<BTreeMap<_, _>>>()?;
            let req = FilterDatasetRequest {
                scores: (!scores.is_empty()).then_some(scores),
                metadata: (!metadata.is_empty()).then_some(metadata),
                created_after: created_after.map(Value::from),
                created_before: created_before.map(Value::from),
                ids: (!ids.is_empty()).then_some(ids),
                sample: sample.map(|size| FilterDatasetRequestSample { size, seed }),
                version,
                name,
            };
            let c = ctx.client().await?;
            let d = c.datasets().filter(&dataset, &req).await?;
            out.line(format!(
                "✓ View {}: {} records",
                d.name,
                thousands(d.record_count)
            ));
            out.done(&d)
        }
        DatasetsCmd::Download {
            name,
            output,
            format,
            version,
            raw,
        } => {
            let parquet = format == "parquet";
            let path = output.unwrap_or_else(|| PathBuf::from(format!("{name}.{format}")));
            let opts = DatasetDownloadOptions {
                format: if parquet {
                    DatasetExportFormat::Parquet
                } else {
                    DatasetExportFormat::Jsonl
                },
                version,
                include_raw: raw,
                ..Default::default()
            };
            let c = ctx.client().await?;
            let written = if format == "csv" {
                csv::download(&c, &name, &path, &opts).await?
            } else {
                c.datasets().download(&name, &path, &opts).await?
            };
            out.line(format!("✓ Wrote {} to {}", name, written.display()));
            out.done(&json!({ "dataset": name, "path": written, "format": format }))
        }
        DatasetsCmd::Imports { action } => imports(ctx, action).await,
        DatasetsCmd::Import { source } => match source {
            DatasetImportCmd::File(a) => import(ctx, a).await,
            DatasetImportCmd::Hf {
                repo,
                name,
                split,
                config,
                revision,
                limit,
                columns,
                metadata_columns,
                keep_extra_metadata,
                integration,
                wait,
            } => {
                let c = ctx.client().await?;
                let mut cols = HfColumnMapping::default();
                for spec in &columns {
                    let (k, v) = spec.split_once('=').ok_or_else(|| {
                        CliError::usage(format!("--column expects FIELD=COLUMN, got '{}'", spec))
                    })?;
                    cols.set(k.trim(), v.trim().to_string())
                        .map_err(CliError::usage)?;
                }
                let meta_cols = parse_metadata_columns(&metadata_columns)?;
                let name = name.unwrap_or_else(|| {
                    repo.rsplit('/')
                        .next()
                        .unwrap_or(&repo)
                        .to_ascii_lowercase()
                });
                let source = ImportSource {
                    kind: ImportSourceKind::Hf,
                    repo: Some(repo.clone()),
                    split: split.clone(),
                    config: config.clone(),
                    revision,
                    columns: if cols.is_empty() { None } else { Some(cols) },
                    metadata_columns: (!meta_cols.is_empty()).then_some(meta_cols),
                    keep_extra_metadata: keep_extra_metadata.then_some(true),
                    limit,
                    integration,
                    ..Default::default()
                };
                let hint = ImportHint::Hf {
                    repo: repo.clone(),
                    split,
                    config,
                };
                let spinner = if !wait.no_wait {
                    let paint = Paint::for_stderr(out, ctx.global.plain);
                    Some(Spinner::start(
                        out,
                        ctx.global.plain,
                        hint.fetching_label(paint),
                    ))
                } else {
                    None
                };
                let job = c.datasets().from_hf(&name, source, None).await?;
                if !spinner.as_ref().is_some_and(Spinner::is_active) {
                    out.note(format!(
                        "Importing {} into dataset {} (job {})",
                        repo, name, job.id
                    ));
                }
                finish_import(ctx, &c, job, &wait, Some(&hint), spinner).await
            }
            DatasetImportCmd::Benchmark {
                benchmark,
                limit,
                name,
                wait,
            } => {
                let c = ctx.client().await?;
                let name = name.unwrap_or_else(|| match limit {
                    Some(n) => format!("{}-{}", benchmark, n),
                    None => benchmark.clone(),
                });
                let hint = ImportHint::Benchmark {
                    benchmark: benchmark.clone(),
                };
                let spinner = if !wait.no_wait {
                    let paint = Paint::for_stderr(out, ctx.global.plain);
                    Some(Spinner::start(
                        out,
                        ctx.global.plain,
                        hint.fetching_label(paint),
                    ))
                } else {
                    None
                };
                let job = c
                    .datasets()
                    .from_benchmark(&name, &benchmark, limit)
                    .await?;
                if !spinner.as_ref().is_some_and(Spinner::is_active) {
                    out.note(format!(
                        "Importing benchmark {} into dataset {} (job {})",
                        benchmark, name, job.id
                    ));
                }
                finish_import(ctx, &c, job, &wait, Some(&hint), spinner).await
            }
        },
    }
}

const FILE_FORMATS: [&str; 4] = ["auto", "jsonl", "json", "parquet"];

/// Split the documented `--format` (file format or parser) into the two API fields.
pub fn split_format(
    format: Option<String>,
    connector: Option<String>,
) -> CliResult<(Option<String>, Option<String>)> {
    match format {
        None => Ok((None, connector)),
        Some(f) => {
            let f = f.trim().to_ascii_lowercase().replace('-', "_");
            if FILE_FORMATS.contains(&f.as_str()) {
                Ok((Some(f), connector))
            } else if connector.is_some() {
                Err(CliError::usage(format!(
                    "--format {} is a parser name; drop --connector or pass a file format (auto, jsonl, json, parquet)",
                    f
                )))
            } else {
                Ok((None, Some(f)))
            }
        }
    }
}

pub async fn import(ctx: &Ctx, a: ImportArgs) -> CliResult {
    let c = ctx.client().await?;
    let (format, connector) = split_format(a.format, a.connector)?;
    let size = std::fs::metadata(&a.file)
        .map_err(|e| CliError::usage(format!("{}: {}", a.file.display(), e)))?
        .len();
    let filename = a.file.display().to_string();
    let hint = ImportHint::File {
        path: filename.clone(),
    };
    let spinner = if !a.wait.no_wait {
        let paint = Paint::for_stderr(&ctx.out, ctx.global.plain);
        Some(Spinner::start(
            &ctx.out,
            ctx.global.plain,
            format!(
                "Uploading {} {}",
                sanitize_inline_text(&filename),
                paint.dim(format!("({})", bytes(size as i64)))
            ),
        ))
    } else {
        None
    };
    if !spinner.as_ref().is_some_and(Spinner::is_active) {
        ctx.out.note(format!(
            "Uploading {} ({} bytes) to dataset {}",
            filename,
            thousands(size as i64),
            a.dataset
        ));
    }
    let job = c
        .datasets()
        .import_file(
            &a.dataset,
            &a.file,
            &ImportFileOptions { format, connector },
        )
        .await?;
    // The server imports a file into a dataset once; a re-run gets that import back.
    if job.status == ImportStatus::Completed {
        if let Some(s) = spinner {
            s.finish();
        }
        ctx.out.note(format!(
            "{} was already imported into {} as version {} (import {}); nothing new was added.",
            filename,
            job.dataset,
            job.dataset_version
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".into()),
            job.id
        ));
        return finish_import(ctx, &c, job, &a.wait, Some(&hint), None).await;
    }
    finish_import(ctx, &c, job, &a.wait, Some(&hint), spinner).await
}

#[derive(Debug, Clone)]
enum ImportHint {
    Hf {
        repo: String,
        split: Option<String>,
        config: Option<String>,
    },
    Benchmark {
        benchmark: String,
    },
    File {
        path: String,
    },
}

impl ImportHint {
    fn fetching_label(&self, paint: Paint) -> String {
        match self {
            ImportHint::Hf {
                repo,
                split,
                config,
            } => format_hf_fetching(repo, split.as_deref(), config.as_deref(), paint),
            ImportHint::Benchmark { benchmark } => {
                format!("Fetching benchmark {}", sanitize_inline_text(benchmark))
            }
            ImportHint::File { path } => format!("Importing {}", sanitize_inline_text(path)),
        }
    }
}

fn format_hf_fetching(
    repo: &str,
    split: Option<&str>,
    config: Option<&str>,
    paint: Paint,
) -> String {
    let repo = sanitize_inline_text(repo);
    let config = config.map(sanitize_inline_text);
    let split = split.map(sanitize_inline_text);
    match (config, split) {
        (Some(c), Some(s)) => {
            format!(
                "Fetching hf://{repo} {}",
                paint.dim(format!("(config: {c}, split: {s})"))
            )
        }
        (Some(c), None) => format!(
            "Fetching hf://{repo} {}",
            paint.dim(format!("(config: {c})"))
        ),
        (None, Some(s)) => format!(
            "Fetching hf://{repo} {}",
            paint.dim(format!("(split: {s})"))
        ),
        (None, None) => format!("Fetching hf://{repo}"),
    }
}

fn import_known_total(job: &ImportJob) -> Option<i64> {
    for key in ["total_rows", "total_records", "total"] {
        if let Some(n) = job.source.get(key).and_then(Value::as_i64) {
            if n > 0 {
                return Some(n);
            }
        }
    }
    None
}

fn import_progress_label(job: &ImportJob, hint: Option<&ImportHint>, paint: Paint) -> String {
    if job.imported_count > 0 {
        let imported = job.imported_count;
        if let Some(total) = import_known_total(job).filter(|&t| t >= imported) {
            return format!(
                "Importing records   {}  {}",
                progress_bar(imported, total, 24, paint),
                progress_fraction(imported, total, paint)
            );
        }
        return format!("Importing records   {} imported", thousands(imported));
    }
    if let Some(h) = hint {
        return h.fetching_label(paint);
    }
    match job.source.get("kind").and_then(Value::as_str) {
        Some("hf") => {
            let repo = job
                .source
                .get("repo")
                .and_then(Value::as_str)
                .unwrap_or(&job.dataset);
            let split = job.source.get("split").and_then(Value::as_str);
            let config = job.source.get("config").and_then(Value::as_str);
            format_hf_fetching(repo, split, config, paint)
        }
        Some("benchmark") => {
            let b = job
                .source
                .get("benchmark")
                .and_then(Value::as_str)
                .unwrap_or(&job.dataset);
            format!("Fetching benchmark {}", sanitize_inline_text(b))
        }
        Some("provider") => {
            let p = job
                .source
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("source");
            format!(
                "Syncing {} into {}",
                sanitize_inline_text(p),
                sanitize_inline_text(&job.dataset)
            )
        }
        _ => format!(
            "Importing records into {}",
            sanitize_inline_text(&job.dataset)
        ),
    }
}

const MIN_IMPORT_POLL_MS: u64 = 10;

fn parse_import_poll_override(raw: Option<&str>) -> Option<Duration> {
    raw.and_then(|v| v.parse::<u64>().ok())
        .map(|ms| Duration::from_millis(ms.max(MIN_IMPORT_POLL_MS)))
}

fn unit_random() -> f64 {
    let mut buf = [0u8; 8];
    if getrandom::getrandom(&mut buf).is_err() {
        return 0.5;
    }
    (u64::from_le_bytes(buf) >> 11) as f64 / ((1u64 << 53) as f64)
}

fn next_poll_sleep(
    delay: &mut Duration,
    max_interval: Duration,
    remaining: Duration,
    fixed: Option<Duration>,
    jitter_unit: f64,
) -> Duration {
    if let Some(d) = fixed {
        return d.min(remaining);
    }
    let base = (*delay).min(remaining);
    let jitter = 0.9 + jitter_unit.clamp(0.0, 1.0) * 0.2;
    let sleep = base.mul_f64(jitter).min(remaining);
    *delay = (*delay * 2).min(max_interval);
    sleep
}

async fn wait_import_animated(
    ctx: &Ctx,
    c: &Client,
    id: &str,
    initial: Option<&ImportJob>,
    timeout: Duration,
    hint: Option<&ImportHint>,
    existing_spinner: Option<Spinner>,
) -> CliResult<ImportJob> {
    let out = &ctx.out;
    let paint = Paint::for_stderr(out, ctx.global.plain);
    let initial_label = initial
        .map(|job| import_progress_label(job, hint, paint))
        .unwrap_or_else(|| format!("Waiting for import {}", sanitize_inline_text(id)));
    let spinner = match existing_spinner {
        Some(s) => {
            s.set_message(initial_label);
            s
        }
        None => Spinner::start(out, ctx.global.plain, initial_label),
    };
    let wait_opts = WaitOptions::default().timeout(timeout);
    let fixed_poll =
        parse_import_poll_override(std::env::var("GRAD_IMPORT_POLL_MS").ok().as_deref());
    let started = Instant::now();
    let mut delay = wait_opts.interval;
    let mut transient_errors = 0u32;
    let mut last_status = initial
        .map(|job| job.status.as_str().to_string())
        .unwrap_or_else(|| "unknown".to_string());
    loop {
        match c.imports().get(id).await {
            Ok(job) => {
                transient_errors = 0;
                last_status = job.status.as_str().to_string();
                match job.status {
                    ImportStatus::Completed => {
                        if let Some(version) = job.dataset_version {
                            spinner.set_message(format!(
                                "Finalizing {} {}",
                                sanitize_inline_text(&job.dataset),
                                paint.dim(format!("(v{version})"))
                            ));
                            // Match SDK `Imports::wait`: the dataset fold phase gets the full
                            // `--timeout` budget, independent of terminal mode.
                            c.datasets()
                                .wait_ready(&job.dataset, version, &wait_opts)
                                .await?;
                        }
                        spinner.finish();
                        return Ok(job);
                    }
                    ImportStatus::Failed => {
                        spinner.finish();
                        return Err(grad_sdk::Error::ImportFailed(Box::new(job)).into());
                    }
                    _ => {
                        spinner.set_message(import_progress_label(&job, hint, paint));
                    }
                }
            }
            Err(e) if e.is_transient() && transient_errors < wait_opts.max_transient_errors => {
                transient_errors += 1;
            }
            Err(e) => {
                spinner.finish();
                return Err(e.into());
            }
        }
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            spinner.finish();
            return Err(grad_sdk::Error::WaitTimeout {
                what: "import".into(),
                id: id.to_string(),
                status: last_status,
                after: started.elapsed(),
            }
            .into());
        }
        let sleep = next_poll_sleep(
            &mut delay,
            wait_opts.max_interval,
            remaining,
            fixed_poll,
            unit_random(),
        );
        tokio::time::sleep(sleep).await;
    }
}

async fn finish_import(
    ctx: &Ctx,
    c: &Client,
    job: ImportJob,
    wait: &ImportWaitArgs,
    hint: Option<&ImportHint>,
    spinner: Option<Spinner>,
) -> CliResult {
    let out = &ctx.out;
    if wait.no_wait {
        if let Some(s) = spinner {
            s.finish();
        }
        out.line(format!("✓ Queued import {} into {}", job.id, job.dataset));
        out.line(format!(
            "  Check it with: grad datasets imports get {}",
            job.id
        ));
        return out.done(&job);
    }
    on_interrupt(format!(
        "stopped waiting; import {} keeps running (check it with `grad datasets imports get {}`)",
        job.id, job.id
    ));
    let timeout = Duration::from_secs(wait.timeout);
    let done = if spinner_enabled(out, ctx.global.plain) {
        wait_import_animated(ctx, c, &job.id, Some(&job), timeout, hint, spinner).await?
    } else {
        if let Some(s) = spinner {
            s.finish();
        }
        let opts = WaitOptions::default().timeout(timeout);
        c.imports().wait(&job.id, &opts).await?
    };
    print_import_styled(out, ctx.global.plain, &done, hint);
    out.done(&done)
}

pub(crate) fn print_import(out: &Out, plain: bool, j: &ImportJob) {
    print_import_styled(out, plain, j, None);
}

fn format_import_source(j: &ImportJob, hint: Option<&ImportHint>, paint: Paint) -> String {
    match j.source.get("kind").and_then(Value::as_str) {
        Some("hf") => {
            let repo = j
                .source
                .get("repo")
                .and_then(Value::as_str)
                .unwrap_or(&j.dataset);
            let split = j.source.get("split").and_then(Value::as_str);
            let config = j.source.get("config").and_then(Value::as_str);
            let suffix = match (config, split) {
                (Some(c), Some(s)) => format!(" ({c} · {s})"),
                (Some(c), None) => format!(" ({c})"),
                (None, Some(s)) => format!(" ({s})"),
                (None, None) => String::new(),
            };
            if suffix.is_empty() {
                format!("hf://{repo}")
            } else {
                format!("hf://{repo}{}", paint.dim(suffix))
            }
        }
        Some("benchmark") => {
            let b = j
                .source
                .get("benchmark")
                .and_then(Value::as_str)
                .unwrap_or(&j.dataset);
            format!("benchmark://{b}")
        }
        Some("provider") => {
            let provider = j
                .source
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("provider");
            format!("synced from {provider}")
        }
        _ => match hint {
            Some(ImportHint::Hf {
                repo,
                split,
                config,
                ..
            }) => {
                let suffix = match (config.as_deref(), split.as_deref()) {
                    (Some(c), Some(s)) => format!(" ({c} · {s})"),
                    (Some(c), None) => format!(" ({c})"),
                    (None, Some(s)) => format!(" ({s})"),
                    (None, None) => String::new(),
                };
                if suffix.is_empty() {
                    format!("hf://{repo}")
                } else {
                    format!("hf://{repo}{}", paint.dim(suffix))
                }
            }
            Some(ImportHint::Benchmark { benchmark, .. }) => format!("benchmark://{benchmark}"),
            Some(ImportHint::File { path }) => {
                format!("{path} {}", paint.dim(format!("(parser {})", j.connector)))
            }
            None => format!("parser {}", j.connector),
        },
    }
}

fn format_import_lines(j: &ImportJob, hint: Option<&ImportHint>, paint: Paint) -> Vec<String> {
    let mut lines = Vec::new();
    let header = match j.status {
        ImportStatus::Completed => format!(
            "  {} {} {}",
            paint.green("✓"),
            paint.bold(format!("Dataset {}", j.dataset)),
            paint.green("ready")
        ),
        ImportStatus::Failed => format!(
            "  {} {} {}",
            paint.red("✗"),
            paint.bold(format!("Dataset {}", j.dataset)),
            paint.red("failed")
        ),
        _ => format!(
            "  {} {} {}",
            paint.cyan("•"),
            paint.bold(format!("Dataset {}", j.dataset)),
            paint.cyan(j.status.as_str())
        ),
    };
    lines.push(String::new());
    lines.push(header);
    lines.push(String::new());

    let dropped_text = format!("{} dropped", thousands(j.dropped_count));
    let dropped_styled = if j.dropped_count > 0 {
        paint.yellow(dropped_text)
    } else {
        paint.dim(dropped_text)
    };
    let records = format!(
        "{} imported {} {}",
        thousands(j.imported_count),
        paint.dim("·"),
        dropped_styled
    );
    let version = match j.dataset_version {
        Some(v) => paint.cyan(format!("v{v}")),
        None => paint.dim("-"),
    };

    let mut rows = vec![
        ("source", format_import_source(j, hint, paint)),
        ("records", records),
        ("version", version),
    ];
    if !j.detected_scores.is_empty() {
        rows.push(("scores", j.detected_scores.join(", ")));
    }
    if let Some(error) = &j.error {
        rows.push(("error", paint.red(error)));
    }
    lines.extend(kv_lines(&rows, paint));

    if !j.drop_reasons.is_empty() {
        lines.push(String::new());
        for r in j.drop_reasons.iter().take(10) {
            lines.push(format!("    {} {}", paint.yellow("dropped:"), r));
        }
        if j.drop_reasons.len() > 10 {
            lines.push(format!(
                "    {}",
                paint.dim(format!(
                    "... {} more drop reasons (see --json)",
                    j.drop_reasons.len() - 10
                ))
            ));
        }
    }
    lines
}

fn print_import_styled(out: &Out, plain: bool, j: &ImportJob, hint: Option<&ImportHint>) {
    if out.json {
        return;
    }
    if let Some(sync) = &j.sync {
        let provider = j
            .source
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("source");
        out.line(format!(
            "{provider} sync {} for {} · {}",
            j.id, j.dataset, j.status
        ));
        out.line(format!(
            "  Dataset changes: {} new, {} updated{}",
            thousands(sync.new_rows),
            thousands(sync.updated_rows),
            j.dataset_version
                .map(|version| format!(" (version {version})"))
                .unwrap_or_default(),
        ));
        if j.status == ImportStatus::Completed && j.dataset_version.is_none() {
            out.line(if sync.deferred_rows > 0 {
                format!(
                    "  {} records wait for their trace content.",
                    thousands(sync.deferred_rows)
                )
            } else if sync.fetched_traces == 0 && sync.fetched_scores == 0 {
                "  No provider objects matched the range and filters.".into()
            } else if sync.filtered_rows + sync.sampled_out_rows + sync.capped_rows > 0 {
                "  No eligible dataset rows changed.".into()
            } else {
                "  The provider data did not change any dataset rows.".into()
            });
        }
        out.line(format!(
            "  Fetched: {} traces, {} scores · {} filtered, {} deferred, {} sampled out, {} capped, {} errors",
            thousands(sync.fetched_traces),
            thousands(sync.fetched_scores),
            thousands(sync.filtered_rows),
            thousands(sync.deferred_rows),
            thousands(sync.sampled_out_rows),
            thousands(sync.capped_rows),
            thousands(sync.error_count),
        ));
        if let (Some(from), Some(to)) = (&sync.from, &sync.to) {
            out.line(format!("  Range: {from} to {to}"));
        }
        if let Some(from) = &sync.reconciled_from {
            out.line(format!("  Reconciled from: {from}"));
        }
        if sync.has_more {
            out.line("  More records remain in this sync range. The source can resume from its checkpoint.");
        }
        if let Some(error) = &j.error {
            out.line(format!("  Error: {error}"));
        }
        return;
    }
    let paint = Paint::for_out(out, plain);
    for line in format_import_lines(j, hint, paint) {
        out.line(line);
    }
}

pub async fn imports(ctx: &Ctx, action: ImportsCmd) -> CliResult {
    let c = ctx.client().await?;
    let out = &ctx.out;
    match action {
        ImportsCmd::List {
            status,
            dataset,
            page: p,
        } => {
            let filter = ImportFilter {
                status: status.iter().map(|s| s.as_str().into()).collect(),
                dataset,
            };
            let res = c.imports().list(&filter, &page(&p)).await?;
            out.table(
                &[
                    "id", "dataset", "status", "imported", "updated", "dropped", "created",
                ],
                res.data
                    .iter()
                    .map(|j| {
                        vec![
                            j.id.clone(),
                            j.dataset.clone(),
                            j.status.to_string(),
                            thousands(j.sync.as_ref().map_or(j.imported_count, |s| s.new_rows)),
                            j.sync
                                .as_ref()
                                .map(|s| thousands(s.updated_rows))
                                .unwrap_or_else(|| "-".into()),
                            thousands(j.dropped_count),
                            when(&j.created_at),
                        ]
                    })
                    .collect(),
            );
            out.done(&res)
        }
        ImportsCmd::Get { id } => {
            let j = c.imports().get(&id).await?;
            if j.sync.is_some() {
                print_import(out, ctx.global.plain, &j);
                return out.done(&j);
            }
            out.kv(&[
                ("id", j.id.clone()),
                ("dataset", j.dataset.clone()),
                ("status", j.status.to_string()),
                ("imported", thousands(j.imported_count)),
                ("dropped", thousands(j.dropped_count)),
                ("error", j.error.clone().unwrap_or_else(|| "-".into())),
            ]);
            out.done(&j)
        }
        ImportsCmd::Wait { id, timeout } => {
            let dur = Duration::from_secs(timeout);
            let j = if spinner_enabled(out, ctx.global.plain) {
                wait_import_animated(ctx, &c, &id, None, dur, None, None).await?
            } else {
                let opts = WaitOptions::default().timeout(dur);
                c.imports().wait(&id, &opts).await?
            };
            print_import_styled(out, ctx.global.plain, &j, None);
            out.done(&j)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_flag_maps_to_format_or_connector() {
        assert_eq!(split_format(None, None).unwrap(), (None, None));
        assert_eq!(
            split_format(Some("JSONL".into()), None).unwrap(),
            (Some("jsonl".into()), None)
        );
        assert_eq!(
            split_format(Some("otel".into()), None).unwrap(),
            (None, Some("otel".into()))
        );
        assert_eq!(
            split_format(Some("parquet".into()), Some("otel".into())).unwrap(),
            (Some("parquet".into()), Some("otel".into()))
        );
        assert!(split_format(Some("otel".into()), Some("langfuse".into())).is_err());
        assert_eq!(
            split_format(Some("openai-chat".into()), None).unwrap(),
            (None, Some("openai_chat".into()))
        );
    }

    #[test]
    fn metadata_columns_parses_key_column_pairs() {
        let m = parse_metadata_columns(&["source=dataset_src".into(), " lang = locale ".into()])
            .unwrap();
        assert_eq!(m.get("source").map(String::as_str), Some("dataset_src"));
        assert_eq!(m.get("lang").map(String::as_str), Some("locale"));
        assert!(parse_metadata_columns(&["missing_equals".into()]).is_err());
        assert!(parse_metadata_columns(&["=col".into()]).is_err());
        assert!(parse_metadata_columns(&["key=".into()]).is_err());
    }

    #[test]
    fn import_summary_matches_demo_layout() {
        let mut source = BTreeMap::new();
        source.insert("kind".into(), json!("hf"));
        source.insert("repo".into(), json!("dvgodoy/yoda_sentences"));
        source.insert("split".into(), json!("train"));
        let job = ImportJob {
            id: "imp_1".into(),
            dataset: "yoda_sentences".into(),
            status: ImportStatus::Completed,
            source,
            imported_count: 720,
            dropped_count: 0,
            dataset_version: Some(1),
            ..Default::default()
        };

        let plain = format_import_lines(&job, None, Paint::plain()).join("\n");
        assert_eq!(
            plain,
            "\n  ✓ Dataset yoda_sentences ready\n\n    source   hf://dvgodoy/yoda_sentences (train)\n    records  720 imported · 0 dropped\n    version  v1"
        );

        let colored = format_import_lines(&job, None, Paint::colored()).join("\n");
        assert!(colored.contains("\x1b[32m✓\x1b[0m"));
        assert!(colored.contains("\x1b[1mDataset yoda_sentences\x1b[0m"));
        assert!(colored.contains("\x1b[32mready\x1b[0m"));
        assert!(colored.contains("\x1b[36mv1\x1b[0m"));
    }

    #[test]
    fn import_progress_label_renders_fetching_and_progress_bar() {
        let mut source = BTreeMap::new();
        source.insert("kind".into(), json!("hf"));
        source.insert("repo".into(), json!("dvgodoy/yoda_sentences"));
        source.insert("split".into(), json!("train"));
        source.insert("total_rows".into(), json!(720));

        let fetching = ImportJob {
            dataset: "yoda_sentences".into(),
            status: ImportStatus::Running,
            source: source.clone(),
            imported_count: 0,
            ..Default::default()
        };
        assert_eq!(
            import_progress_label(&fetching, None, Paint::plain()),
            "Fetching hf://dvgodoy/yoda_sentences (split: train)"
        );

        let importing = ImportJob {
            dataset: "yoda_sentences".into(),
            status: ImportStatus::Running,
            source,
            imported_count: 80,
            ..Default::default()
        };
        let line = import_progress_label(&importing, None, Paint::plain());
        assert!(line.starts_with("Importing records   "), "{line}");
        assert!(line.contains('━'), "{line}");
        assert!(line.ends_with("  80/720"), "{line}");

        let mut limit_only = BTreeMap::new();
        limit_only.insert("kind".into(), json!("hf"));
        limit_only.insert("repo".into(), json!("org/small"));
        limit_only.insert("limit".into(), json!(1000));
        let capped = ImportJob {
            dataset: "small".into(),
            status: ImportStatus::Running,
            source: limit_only,
            imported_count: 300,
            ..Default::default()
        };
        assert_eq!(import_known_total(&capped), None);
        assert_eq!(
            import_progress_label(&capped, None, Paint::plain()),
            "Importing records   300 imported"
        );
    }

    #[test]
    fn import_poll_backoff_matches_sdk_and_clamps_override_and_remaining() {
        assert_eq!(
            parse_import_poll_override(Some("0")),
            Some(Duration::from_millis(MIN_IMPORT_POLL_MS))
        );
        assert_eq!(
            parse_import_poll_override(Some("25")),
            Some(Duration::from_millis(25))
        );
        assert_eq!(parse_import_poll_override(None), None);

        let opts = WaitOptions::default();
        let mut delay = opts.interval;
        let rem = Duration::from_secs(60);
        // jitter_unit = 0.5 -> multiplier = 1.0
        assert_eq!(
            next_poll_sleep(&mut delay, opts.max_interval, rem, None, 0.5),
            Duration::from_millis(500)
        );
        assert_eq!(
            next_poll_sleep(&mut delay, opts.max_interval, rem, None, 0.5),
            Duration::from_secs(1)
        );
        assert_eq!(
            next_poll_sleep(&mut delay, opts.max_interval, rem, None, 0.5),
            Duration::from_secs(2)
        );
        assert_eq!(
            next_poll_sleep(&mut delay, opts.max_interval, rem, None, 0.5),
            Duration::from_secs(4)
        );
        assert_eq!(
            next_poll_sleep(&mut delay, opts.max_interval, rem, None, 0.5),
            Duration::from_secs(5)
        );
        assert_eq!(
            next_poll_sleep(&mut delay, opts.max_interval, rem, None, 0.5),
            Duration::from_secs(5)
        );
        // Never sleeps past remaining time, even with max positive jitter.
        let short_rem = Duration::from_millis(120);
        assert_eq!(
            next_poll_sleep(&mut delay, opts.max_interval, short_rem, None, 1.0),
            short_rem
        );
    }
}
