//! Offline trace readiness: "do I have enough traces, and are they safe to train on?"
//!
//! Counts distinct examples, checks score signal, finds likely PII and secrets,
//! and can write a redacted copy. Never prints matched values.
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    io::{BufWriter, Write},
    path::Path,
};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use super::local::rows;
use crate::output::{pct, CliError, CliResult, Out};

/// Rough distinct-example targets per stage. These are heuristics from
/// small-model fine-tuning practice, not guarantees.
const TIERS: [(usize, &str, &str); 4] = [
    (
        0,
        "collecting",
        "Use these as eval cases; keep collecting traces",
    ),
    (
        50,
        "eval-ready",
        "Enough for an eval set or prompt optimization (GEPA)",
    ),
    (
        300,
        "sft-ready",
        "Enough for a LoRA SFT run on a narrow task",
    ),
    (
        1000,
        "rl-ready",
        "Enough for RL or distillation with a held-out eval split",
    ),
];

/// One sensitive match: kind and byte range inside the scanned string.
type Hit = (&'static str, usize, usize);

pub(crate) fn scan(text: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    for (start, end) in tokens(text) {
        let token = &text[start..end];
        if let Some(kind) = classify(token) {
            hits.push((kind, start, end));
        }
    }
    hits.extend(digit_runs(text, &hits));
    hits.sort_by_key(|hit| hit.1);
    hits
}

/// Replace every match with a typed placeholder such as `<EMAIL>`.
pub(crate) fn redact(text: &str) -> (String, Vec<&'static str>) {
    let hits = scan(text);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (kind, start, end) in &hits {
        out.push_str(&text[at..*start]);
        out.push('<');
        out.push_str(&kind.to_uppercase());
        out.push('>');
        at = *end;
    }
    out.push_str(&text[at..]);
    (out, hits.into_iter().map(|hit| hit.0).collect())
}

/// Whitespace-separated tokens with surrounding punctuation trimmed.
fn tokens(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let trim = |c: char| "()[]{}<>\"'`,;:!?.".contains(c);
    text.split_whitespace().map(move |word| {
        let offset = word.as_ptr() as usize - text.as_ptr() as usize;
        let start = offset + (word.len() - word.trim_start_matches(trim).len());
        let end = offset + word.trim_end_matches(trim).len();
        (start, end.max(start))
    })
}

fn classify(token: &str) -> Option<&'static str> {
    if token.is_empty() {
        return None;
    }
    if is_secret(token) {
        return Some("secret");
    }
    if is_email(token) {
        return Some("email");
    }
    if is_card(token) {
        return Some("card");
    }
    if is_ipv4(token) {
        return Some("ipv4");
    }
    None
}

fn is_secret(token: &str) -> bool {
    const PREFIXES: [&str; 9] = [
        "sk-", "sk_live_", "rk_live_", "ghp_", "gho_", "github_pat_", "xoxb-", "xoxp-", "AKIA",
    ];
    let body_ok = |rest: &str| {
        rest.len() >= 16
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    PREFIXES
        .iter()
        .any(|prefix| token.strip_prefix(prefix).is_some_and(body_ok))
}

fn is_email(token: &str) -> bool {
    let Some((local, domain)) = token.split_once('@') else {
        return false;
    };
    let label_ok = |s: &str| {
        !s.is_empty()
            && s
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._%+-".contains(c))
    };
    let tld = domain.rsplit('.').next().unwrap_or_default();
    label_ok(local)
        && label_ok(domain)
        && domain.contains('.')
        && tld.len() >= 2
        && tld.chars().all(|c| c.is_ascii_alphabetic())
}

fn is_card(token: &str) -> bool {
    if !token.chars().all(|c| c.is_ascii_digit() || c == '-') {
        return false;
    }
    let digits: Vec<u32> = token.chars().filter_map(|c| c.to_digit(10)).collect();
    (13..=19).contains(&digits.len()) && luhn(&digits)
}

fn luhn(digits: &[u32]) -> bool {
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| match (i % 2 == 1, d * 2) {
            (true, doubled) if doubled > 9 => doubled - 9,
            (true, doubled) => doubled,
            (false, _) => *d,
        })
        .sum();
    sum % 10 == 0
}

fn is_ipv4(token: &str) -> bool {
    let parts: Vec<&str> = token.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.len() <= 3
                && part.chars().all(|c| c.is_ascii_digit())
                && part.parse::<u16>().is_ok_and(|n| n <= 255)
        })
        // Version strings like 1.2.3.4 are rare in traces; loopback and zeros are not PII.
        && !matches!(parts[0], "0" | "127")
}

/// Phone and card numbers often contain spaces, so scan runs of digits and
/// separators directly instead of whitespace tokens.
fn digit_runs(text: &str, taken: &[Hit]) -> Vec<Hit> {
    let bytes = text.as_bytes();
    let mut hits = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let starts = bytes[i] == b'+' || bytes[i] == b'(' || bytes[i].is_ascii_digit();
        let boundary = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if !(starts && boundary) {
            i += 1;
            continue;
        }
        let mut end = i;
        let mut digits = 0;
        while end < bytes.len() && (bytes[end].is_ascii_digit() || b"+-. ()".contains(&bytes[end]))
        {
            digits += usize::from(bytes[end].is_ascii_digit());
            end += 1;
        }
        while end > i && !bytes[end - 1].is_ascii_digit() {
            end -= 1;
        }
        let separated = text[i..end].contains([' ', '-', '.', '(']) || bytes[i] == b'+';
        let followed_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        let overlaps = taken.iter().any(|(_, s, e)| i < *e && *s < end);
        let run: Vec<u32> = text[i..end].chars().filter_map(|c| c.to_digit(10)).collect();
        let kind = if (13..=19).contains(&digits) && luhn(&run) {
            Some("card")
        } else if (10..=15).contains(&digits) && separated {
            Some("phone")
        } else {
            None
        };
        if let (Some(kind), true, false) = (kind, followed_ok, overlaps) {
            hits.push((kind, i, end));
            i = end;
        } else {
            i = end.max(i + 1);
        }
    }
    hits
}

fn walk_strings(value: &mut Value, f: &mut impl FnMut(&mut String)) {
    match value {
        Value::String(s) => f(s),
        Value::Array(items) => items.iter_mut().for_each(|v| walk_strings(v, f)),
        Value::Object(map) => map.values_mut().for_each(|v| walk_strings(v, f)),
        _ => {}
    }
}

/// The text a model would learn to answer: everything except assistant turns.
fn prompt_key(row: &Value) -> String {
    let mut hasher = Sha256::new();
    match row["messages"].as_array() {
        Some(messages) => messages
            .iter()
            .filter(|m| m["role"] != "assistant")
            .for_each(|m| hasher.update(m["content"].to_string())),
        None => hasher.update(row["prompt"].to_string()),
    }
    hex::encode(&hasher.finalize()[..12])
}

#[derive(Default)]
struct ScoreStats {
    n: usize,
    sum: f64,
    pass: usize,
}

/// A temp file beside `target`, renamed into place only after a full pass,
/// so a bad record never leaves a half-written copy and the input is never
/// truncated even when `target` is another spelling of the same path.
fn open_redacted(input: &Path, target: &Path) -> CliResult<BufWriter<NamedTempFile>> {
    let same = |a: &Path, b: &Path| match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    };
    if same(input, target) {
        return Err(CliError::usage("--redact must write to a different file"));
    }
    let dir = match target.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    NamedTempFile::new_in(dir)
        .map(BufWriter::new)
        .map_err(|e| CliError::usage(format!("Cannot write {}: {e}", target.display())))
}

pub(super) fn readiness(out: &Out, path: &Path, redact_to: Option<&Path>) -> CliResult {
    let mut writer = redact_to.map(|target| open_redacted(path, target)).transpose()?;

    let mut records = 0usize;
    let mut prompts = HashSet::new();
    let mut sessions = BTreeSet::new();
    let mut scores = BTreeMap::<String, ScoreStats>::new();
    let mut pii = BTreeMap::<&'static str, (usize, Vec<usize>)>::new();
    let mut flagged_records = 0usize;
    let mut chars = 0usize;

    for result in rows(path)? {
        let (line, mut row) = result?;
        records += 1;
        prompts.insert(prompt_key(&row));
        if let Some(id) = row["metadata"]["session_id"].as_str() {
            sessions.insert(id.to_owned());
        }
        for (name, value) in row["scores"].as_object().into_iter().flatten() {
            if let Some(x) = value.as_f64() {
                let entry = scores.entry(name.clone()).or_default();
                entry.n += 1;
                entry.sum += x;
                entry.pass += usize::from(x >= 0.5);
            }
        }

        let mut found = Vec::new();
        walk_strings(&mut row, &mut |s| {
            chars += s.chars().count();
            let (clean, kinds) = redact(s);
            if !kinds.is_empty() {
                found.extend(kinds);
                *s = clean;
            }
        });
        flagged_records += usize::from(!found.is_empty());
        for kind in found {
            let (count, lines) = pii.entry(kind).or_default();
            *count += 1;
            if lines.last() != Some(&line) && lines.len() < 5 {
                lines.push(line);
            }
        }
        if let Some(w) = writer.as_mut() {
            writeln!(w, "{row}").map_err(|e| CliError::usage(format!("Write failed: {e}")))?;
        }
    }
    if records == 0 {
        return Err(CliError::usage("The file contains no records"));
    }
    if let (Some(w), Some(target)) = (writer, redact_to) {
        w.into_inner()
            .map_err(|e| CliError::usage(format!("Write failed: {e}")))?
            .persist(target)
            .map_err(|e| CliError::usage(format!("Cannot write {}: {e}", target.display())))?;
    }

    let unique = prompts.len();
    let (floor, tier, advice) = *TIERS
        .iter()
        .rev()
        .find(|(min, ..)| unique >= *min)
        .unwrap_or(&TIERS[0]);
    let next = TIERS.iter().find(|(min, ..)| *min > unique);
    let contrast = scores.values().any(|s| s.pass > 0 && s.pass < s.n);
    let flagged_share = flagged_records as f64 / records as f64;

    // 0–100: volume (60), outcome signal (20), privacy (20).
    let volume = (unique as f64 / 1000.).sqrt().min(1.) * 60.;
    let signal = if contrast {
        20.
    } else if scores.is_empty() {
        0.
    } else {
        8.
    };
    let privacy = if pii.is_empty() || redact_to.is_some() {
        20.
    } else {
        20. * (1. - flagged_share).powi(4)
    };
    let score = (volume + signal + privacy).round() as u32;

    let mut todo = Vec::new();
    if let Some((min, name, _)) = next {
        todo.push(format!(
            "Collect ~{} more distinct prompts to reach {name}",
            min - unique
        ));
    }
    if unique < records {
        todo.push(format!(
            "{} records repeat a prompt; fine for best-of-n or DPO, dedupe for SFT",
            records - unique
        ));
    }
    if scores.is_empty() {
        todo.push("Add `scores` (e.g. resolved: 0/1) so RL, DPO and filtering have a signal".into());
    } else if !contrast {
        todo.push("Every score is all-pass or all-fail; RL and DPO need both outcomes".into());
    }
    if !pii.is_empty() && redact_to.is_none() {
        todo.push(format!(
            "{} records contain likely PII or secrets; rerun with --redact OUT.jsonl",
            flagged_records
        ));
    }

    out.kv(&[
        ("readiness", format!("{score}/100  ({tier})")),
        ("records", records.to_string()),
        (
            "distinct prompts",
            format!("{unique} (tier starts at {floor})"),
        ),
        ("sessions", sessions.len().to_string()),
        ("approx tokens", (chars / 4).to_string()),
        ("records with PII", pct(flagged_share)),
    ]);
    out.line(format!("\n{advice}."));
    if !scores.is_empty() {
        out.line("");
        out.table(
            &["score", "records", "mean", "pass (>=0.5)"],
            scores
                .iter()
                .map(|(name, s)| {
                    vec![
                        name.clone(),
                        s.n.to_string(),
                        format!("{:.2}", s.sum / s.n as f64),
                        pct(s.pass as f64 / s.n as f64),
                    ]
                })
                .collect(),
        );
    }
    if !pii.is_empty() {
        out.line("");
        out.table(
            &["pii", "matches", "first lines"],
            pii.iter()
                .map(|(kind, (count, lines))| {
                    let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
                    vec![kind.to_string(), count.to_string(), lines.join(", ")]
                })
                .collect(),
        );
    }
    if let Some(target) = redact_to {
        out.line(format!("\nWrote redacted copy to {}", target.display()));
    }
    if !todo.is_empty() {
        out.line("\nNext steps:");
        for item in &todo {
            out.line(format!("  - {item}"));
        }
    }

    let score_json: BTreeMap<_, _> = scores
        .iter()
        .map(|(name, s)| {
            (
                name.clone(),
                json!({"records":s.n,"mean":s.sum / s.n as f64,"pass_rate":s.pass as f64 / s.n as f64}),
            )
        })
        .collect();
    let pii_json: BTreeMap<_, _> = pii
        .iter()
        .map(|(kind, (count, lines))| (*kind, json!({"matches":count,"lines":lines})))
        .collect();
    out.done(&json!({
        "score": score,
        "tier": tier,
        "records": records,
        "distinct_prompts": unique,
        "sessions": sessions.len(),
        "approx_tokens": chars / 4,
        "scores": score_json,
        "pii": pii_json,
        "records_with_pii": flagged_records,
        "redacted_to": redact_to.map(|p| p.display().to_string()),
        "next_steps": todo,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<&'static str> {
        scan(text).into_iter().map(|hit| hit.0).collect()
    }

    #[test]
    fn finds_common_pii_and_secrets() {
        assert_eq!(kinds("mail jane.doe+x@example.co.uk now"), ["email"]);
        assert_eq!(kinds("card 4242424242424242."), ["card"]);
        assert_eq!(kinds("card 4242 4242 4242 4242 ok"), ["card"]);
        assert_eq!(kinds("call +1 (415) 555-0134 today"), ["phone"]);
        assert_eq!(kinds("key sk-abcdefghijklmnopqrstuv"), ["secret"]);
        assert_eq!(kinds("from 203.0.113.9"), ["ipv4"]);
    }

    #[test]
    fn ignores_ordinary_numbers_and_ids() {
        assert!(kinds("order #9037 for acct_fake_9037 costs 30 minutes").is_empty());
        assert!(kinds("version 1.2.3 and 127.0.0.1").is_empty());
        assert!(kinds("4242424242424241").is_empty());
    }

    #[test]
    fn redaction_replaces_values_with_placeholders() {
        let (clean, found) = redact("Email a@b.io or call 415-555-0134.");
        assert_eq!(clean, "Email <EMAIL> or call <PHONE>.");
        assert_eq!(found, ["email", "phone"]);
    }
}
