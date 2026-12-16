//! File inspection and planning never require a profile, a server, or a trainer.
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
};

use serde_json::{json, Value};

use crate::{
    output::{CliError, CliResult, Out},
    tui::inline::sanitize_inline_text,
};

pub(super) fn is_path(input: &str) -> bool {
    // Preserve the existing `datasets inspect NAME` alias. Never send a missing
    // path to the API even if it happens to contain a legal dataset name.
    input.contains(['/', '\\']) || input.ends_with(".jsonl") || Path::new(input).is_file()
}

pub(super) fn rows(path: &Path) -> CliResult<impl Iterator<Item = CliResult<(usize, Value)>>> {
    let file = File::open(path)
        .map_err(|e| CliError::usage(format!("Cannot open {}: {e}", path.display())))?;
    Ok(BufReader::new(file)
        .lines()
        .enumerate()
        .filter_map(|(i, line)| {
            let n = i + 1;
            let line = match line {
                Ok(line) if line.trim().is_empty() => return None,
                Ok(line) => line,
                Err(error) => return Some(Err(CliError::usage(format!("Line {n}: {error}")))),
            };
            let row = serde_json::from_str(&line)
                .map_err(|e| CliError::usage(format!("Line {n}: invalid JSON ({e})")))
                .and_then(|row| {
                    grad_core::validate_record(&row)
                        .map_err(|error| CliError::usage(format!("Line {n}: {error}")))?;
                    Ok((n, row))
                });
            Some(row)
        }))
}

fn nonempty(records: usize) -> CliResult {
    if records == 0 {
        Err(CliError::usage("The file contains no records"))
    } else {
        Ok(())
    }
}

pub(crate) fn read_records(path: &Path) -> CliResult<Vec<Value>> {
    let records = rows(path)?
        .map(|result| result.map(|(_, row)| row))
        .collect::<CliResult<Vec<_>>>()?;
    nonempty(records.len())?;
    Ok(records)
}

pub(super) fn inspect(out: &Out, path: &Path) -> CliResult {
    let mut fields = BTreeMap::<String, usize>::new();
    let mut records = 0;
    let mut messages = 0;
    for result in rows(path)? {
        let (_, row) = result?;
        records += 1;
        if let Some(fields_in_row) = row.as_object() {
            for name in fields_in_row.keys() {
                *fields.entry(name.clone()).or_default() += 1;
            }
        }
        messages += row["messages"].as_array().map_or(0, Vec::len);
    }
    nonempty(records)?;
    out.kv(&[
        ("records", records.to_string()),
        ("chat messages", messages.to_string()),
    ]);
    out.table(
        &["field", "records present"],
        fields
            .iter()
            .map(|(key, n)| vec![key.clone(), n.to_string()])
            .collect(),
    );
    out.done(&json!({"records":records,"chat_messages":messages,"field_counts":fields}))
}

fn plan(records: &[Value], recipe: &str, model: Option<&str>) -> CliResult<Value> {
    let mut request = json!({"name":"preview","dataset":"local","recipe":{"kind":recipe}});
    if let Some(id) = model {
        request["recipe"]["model"] = id.into();
    }
    grad_core::plan(&request, records, 1).map_err(|e| CliError::usage(e.to_string()))
}

pub(super) fn validate(
    out: &Out,
    path: &Path,
    recipe: Option<&str>,
    model: Option<&str>,
) -> CliResult {
    let Some(kind) = recipe else {
        let mut count = 0;
        for result in rows(path)? {
            result?;
            count += 1;
        }
        nonempty(count)?;
        out.line(format!("{count} records passed schema validation"));
        return out.done(&json!({"records":count, "valid":true}));
    };
    let records = read_records(path)?;
    let plan = plan(&records, kind, model)?;
    let count = records.len();
    let usable = plan["usable_records"].as_u64().unwrap_or_default();
    if usable < count as u64 {
        return Err(CliError::usage(format!(
            "Only {usable} of {count} records are usable by {kind}"
        ))
        .hint("Review the record shapes or select a different recipe."));
    }
    out.line(format!("All {count} records are usable by {kind}"));
    for warning in plan["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        out.line(sanitize_inline_text(warning));
    }
    out.done(
        &json!({"records":count,"valid":true,"recipe":kind,"model":plan["resolved_config"]["model"],
        "usable_records":usable,"warnings":plan["warnings"]}),
    )
}

pub(super) fn preview(
    out: &Out,
    path: &Path,
    recipe: &str,
    model: Option<&str>,
    limit: usize,
) -> CliResult {
    let mut options = json!({"kind": recipe});
    if let Some(id) = model {
        options["model"] = id.into();
    }
    let mut samples = Vec::new();
    for result in rows(path)?.take(limit) {
        let (line, row) = result?;
        let mut sample = grad_core::preview_options(&row, &options)
            .map_err(|error| CliError::usage(format!("Line {line}: {error}")))?;
        let tokens = sample["estimated_tokens"].as_u64().unwrap_or_default();
        let trained = sample["estimated_trained_tokens"]
            .as_u64()
            .unwrap_or_default();
        sample["estimated_trained_fraction"] = json!(trained as f64 / tokens.max(1) as f64);
        sample["record"] = row;
        sample["line"] = line.into();
        samples.push(sample);
    }
    nonempty(samples.len())?;
    let model = samples[0]["model"].as_str().unwrap_or_default();
    out.line(format!(
        "Preview for {recipe} on {model}. Token counts are estimates per example."
    ));
    for sample in &samples {
        let fraction = sample["estimated_trained_fraction"]
            .as_f64()
            .unwrap_or_default();
        out.line(format!(
            "Line {}  ~{} tokens  ~{:.1}% trained",
            sample["line"],
            sample["estimated_tokens"],
            fraction * 100.
        ));
        if let Some(segments) = sample["segments"].as_array() {
            for segment in segments {
                let kind = if segment["train"] == true {
                    "train"
                } else {
                    "context"
                };
                let text = segment["text"].as_str().unwrap_or_default();
                out.line(format!(
                    "  {kind:7}  ~{} tokens  {}",
                    segment["estimated_tokens"],
                    excerpt(text),
                ));
            }
        } else {
            out.line(excerpt(&sample["record"].to_string()));
        }
    }
    out.done(&json!({"recipe":recipe,"model":model,"examples":samples}))
}

fn excerpt(text: &str) -> String {
    // Template boundaries can be just a newline. Show those tokens explicitly
    // and still strip terminal control codes from user-provided data.
    let text = sanitize_inline_text(&text.replace('\n', "\\n").replace('\t', "\\t"));
    let mut clipped: String = text.chars().take(500).collect();
    if clipped.len() < text.len() {
        clipped.push('…');
    }
    clipped
}
