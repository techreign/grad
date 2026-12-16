//! Command-line definitions (clap derive). Every command and flag has help text.

use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

pub fn help_styles() -> clap::builder::Styles {
    use clap::builder::styling::{AnsiColor, Effects, Style, Styles};
    Styles::styled()
        .header(Style::new().bold())
        .usage(Style::new().bold())
        .literal(AnsiColor::Cyan.on_default())
        .placeholder(Style::new().dimmed())
        .context(Style::new().dimmed())
        .valid(AnsiColor::Green.on_default() | Effects::BOLD)
        .invalid(AnsiColor::Red.on_default() | Effects::BOLD)
        .error(AnsiColor::Red.on_default() | Effects::BOLD)
}

pub const ROOT_HELP_GROUPS: &[(&str, &[&str])] = &[
    (
        "Data & integrations",
        &["datasets", "integrations", "sources"],
    ),
    (
        "Training",
        &[
            "train",
            "serve",
            "runs",
            "models",
            "artifacts",
            "checkpoints",
            "deploy",
            "check",
        ],
    ),
    (
        "Account & tools",
        &[
            "login",
            "logout",
            "whoami",
            "config",
            "keys",
            "usage",
            "ui",
            "docs",
            "doctor",
            "telemetry",
            "completion",
        ],
    ),
    ("Local", &["local"]),
];

/// Subcommands intentionally hidden from root `--help` (and completions) while remaining callable.
#[cfg(test)]
const HIDDEN_ROOT_COMMANDS: &[&str] = &[
    "eval",
    "evals",
    "envs",
    "proxy",
    "tools",
    "import",
    "imports",
    "render",
    "__telemetry-send",
];

pub const G_LOGO: [&str; 6] = [
    "  ▄████████",
    "▄██▀▀▀▀▀▀▀▀",
    "███      ▄▄",
    "███    ▄███",
    "▀▀▀███████▀",
    "   ▀▀▀▀▀▀  ",
];

/// Render the grouped, styled root `grad --help` output directly from clap metadata.
pub fn render_root_help(cmd: &clap::Command, paint: crate::tui::inline::Paint) -> String {
    use std::fmt::Write;

    let mut out = String::new();
    let version = cmd.get_version().unwrap_or(env!("CARGO_PKG_VERSION"));
    let about = cmd.get_about().map(ToString::to_string).unwrap_or_default();

    let _ = writeln!(out);
    let _ = writeln!(out, "  {}", paint.bold(G_LOGO[0]));
    let _ = writeln!(out, "  {}", paint.bold(G_LOGO[1]));
    let _ = writeln!(
        out,
        "  {}    {}  {}",
        paint.bold(G_LOGO[2]),
        paint.bold("grad"),
        paint.dim(format!("v{version}"))
    );
    let _ = writeln!(out, "  {}    {}", paint.bold(G_LOGO[3]), about);
    let _ = writeln!(out, "  {}", paint.bold(G_LOGO[4]));
    let _ = writeln!(out, "  {}", paint.bold(G_LOGO[5]));
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "{} {} {} {}",
        paint.bold("Usage:"),
        paint.cyan("grad"),
        paint.dim("[OPTIONS]"),
        paint.dim("<COMMAND>")
    );

    let sub_width = ROOT_HELP_GROUPS
        .iter()
        .flat_map(|(_, names)| names.iter())
        .map(|n| n.len())
        .max()
        .unwrap_or(0);

    for (heading, names) in ROOT_HELP_GROUPS {
        let _ = writeln!(out);
        let _ = writeln!(out, "{}", paint.bold(format!("{heading}:")));
        for name in *names {
            if let Some(sub) = cmd.get_subcommands().find(|s| s.get_name() == *name) {
                let desc = sub.get_about().map(ToString::to_string).unwrap_or_default();
                let pad = " ".repeat(sub_width.saturating_sub(name.len()));
                let _ = writeln!(out, "  {}{}  {}", paint.cyan(name), pad, desc);
            }
        }
    }

    let mut opt_rows: Vec<(String, usize, String)> = Vec::new();
    for arg in cmd.get_arguments() {
        if arg.is_hide_set() || matches!(arg.get_id().as_str(), "help" | "version") {
            continue;
        }
        let Some(long) = arg.get_long() else {
            continue;
        };
        let mut label = paint.cyan(format!("--{long}"));
        let mut plain_len = 2 + long.len();
        if arg.get_action().takes_values() {
            let val = arg
                .get_value_names()
                .and_then(|v| v.first())
                .map(|s| s.as_str())
                .unwrap_or("VALUE");
            let placeholder = format!(" <{val}>");
            plain_len += placeholder.len();
            label.push_str(&paint.dim(placeholder));
        }
        let mut desc = arg.get_help().map(ToString::to_string).unwrap_or_default();
        if let Some(env) = arg.get_env() {
            let _ = write!(
                desc,
                " {}",
                paint.dim(format!("[env: {}]", env.to_string_lossy()))
            );
        }
        opt_rows.push((label, plain_len, desc));
    }
    opt_rows.push((
        format!("{}, {}", paint.cyan("-h"), paint.cyan("--help")),
        "-h, --help".len(),
        "Print help".into(),
    ));
    opt_rows.push((
        format!("{}, {}", paint.cyan("-V"), paint.cyan("--version")),
        "-V, --version".len(),
        "Print version".into(),
    ));

    let opt_width = opt_rows.iter().map(|(_, len, _)| *len).max().unwrap_or(0);
    let _ = writeln!(out);
    let _ = writeln!(out, "{}", paint.bold("Global options:"));
    for (label, len, desc) in opt_rows {
        let pad = " ".repeat(opt_width.saturating_sub(len));
        let _ = writeln!(out, "  {}{}  {}", label, pad, desc);
    }

    let _ = writeln!(out);
    let _ = write!(
        out,
        "{}{}{}",
        paint.dim("Run "),
        paint.cyan("grad <command> --help"),
        paint.dim(" for details and examples.")
    );
    out
}

#[derive(Parser, Debug)]
#[command(
    name = "grad",
    version,
    about = "Turn production traces into small models that do one job well.",
    styles = help_styles(),
    disable_help_subcommand = false
)]
pub struct Cli {
    #[command(flatten)]
    pub global: Global,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Args, Clone, Default)]
pub struct Global {
    /// API server URL (default: https://api.gradiated.com)
    #[arg(
        long,
        global = true,
        value_name = "URL",
        help_heading = "Global options"
    )]
    pub base_url: Option<String>,

    /// API key (prefer `grad login` or GRADIATED_API_KEY)
    #[arg(
        long,
        global = true,
        value_name = "KEY",
        help_heading = "Global options"
    )]
    pub api_key: Option<String>,

    /// Saved profile from `grad login`
    #[arg(
        long,
        global = true,
        env = "GRADIATED_PROFILE",
        value_name = "NAME",
        hide_env_values = true,
        help_heading = "Global options"
    )]
    pub profile: Option<String>,

    /// Emit JSON output
    #[arg(long, global = true, help_heading = "Global options")]
    pub json: bool,

    /// Plain text output; disable interactive TUI
    #[arg(
        long,
        global = true,
        env = "GRAD_NO_TUI",
        hide_env_values = true,
        value_parser = clap::builder::FalseyValueParser::new(),
        help_heading = "Global options"
    )]
    pub plain: bool,

    /// Disable interactive TUIs, playgrounds, and prompts (for scripts and agents)
    #[arg(
        long,
        global = true,
        env = "GRAD_NON_INTERACTIVE",
        hide_env_values = true,
        value_parser = clap::builder::FalseyValueParser::new(),
        help_heading = "Global options"
    )]
    pub non_interactive: bool,
}

impl Global {
    /// True when interactive TUIs, playgrounds, and prompts must not run.
    pub fn is_non_interactive(&self) -> bool {
        self.non_interactive || self.plain || self.json
    }
}

impl std::fmt::Debug for Global {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Global")
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("profile", &self.profile)
            .field("json", &self.json)
            .field("plain", &self.plain)
            .field("non_interactive", &self.non_interactive)
            .finish()
    }
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Browse and search offline documentation
    #[command(
        args_conflicts_with_subcommands = true,
        after_help = "\
Examples:
  grad docs list --json
  grad docs search resume checkpoint --json
  grad docs show reference/self-hosting"
    )]
    Docs {
        /// Article topic. Omit to list articles.
        topic: Option<String>,
        #[command(subcommand)]
        action: Option<DocsCmd>,
    },

    /// Call hosted MCP tools directly
    #[command(
        hide = true,
        after_help = "\
Prefer native CLI commands for terminal workflows, including scripts.
For example: grad runs examples RUN_ID --fold report --limit 10

Use grad tools when you already have MCP tool names or JSON arguments.
Calls go directly to the configured Grad API using the CLI's credentials.
Run grad tools describe TOOL to find the native command when available."
    )]
    Tools {
        #[command(subcommand)]
        action: ToolsCmd,
    },

    /// Sign in via browser or save an API key
    #[command(after_help = "\
Examples:
  grad login                                   # Cloud: a device code, confirmed in your browser; self-hosted: prompts for an API key
  grad login --device                          # the device code flow only (SSH, remote GPUs, containers)
  grad login --no-browser                      # print the device code's link instead of opening it
  grad login --api-key \"$KEY\"
  echo \"$KEY\" | grad login --api-key-stdin
  grad login --base-url http://127.0.0.1:18787 --profile local

Credentials are written to $XDG_CONFIG_HOME/gradiated/config.json (mode 0600).")]
    Login(LoginArgs),

    /// Revoke session and remove saved credentials
    Logout,

    /// Show active workspace, auth, and server info
    Whoami,

    /// Show active CLI configuration
    Config {
        #[command(subcommand)]
        action: ConfigCmd,
    },

    /// List and inspect trainable base models
    #[command(aliases = ["model", "base-models"])]
    Models {
        #[command(subcommand)]
        action: ModelsCmd,
    },

    /// Create, push, render, score, filter, and import datasets
    #[command(alias = "dataset")]
    Datasets {
        #[command(subcommand)]
        action: DatasetsCmd,
    },

    /// Build, push, pull, and verify Harbor & sandbox environments
    #[command(hide = true, aliases = ["env", "environment", "environments"])]
    Envs {
        #[command(subcommand)]
        action: EnvsCmd,
    },

    /// Upload traces into a dataset
    #[command(
        hide = true,
        after_help = "\
Examples:
  grad import ./support_traces.jsonl --dataset support-prod
  grad import ./traces.parquet --format otel --dataset support-prod --json

--format takes a file format (auto, jsonl, json, parquet) or a parser
(grad_trajectories, openai_chat, gradiated, otel, langfuse, posthog,
braintrust, langsmith). The file is streamed, never loaded into memory.
Imports run on a trainer worker; the command waits for it unless --no-wait."
    )]
    Import(ImportArgs),

    /// List, inspect, and wait on dataset import jobs
    #[command(hide = true)]
    Imports {
        #[command(subcommand)]
        action: ImportsCmd,
    },

    /// Preview chat-template rendering and loss masks
    #[command(hide = true)]
    Render(RenderArgs),

    /// Plan or start a training run
    #[command(after_help = "\
Examples:
  grad train --dataset support-prod --name support-router --recipe router --plan
  grad train --dataset support-prod --name support-router --recipe router --wait
  grad train --dataset ticket-triage --name ticket-triage --recipe decision-model --wait
  grad train -f recipe.yaml --plan
  grad train -f recipe.yaml --set lr_scale=0.5 --wait
  grad train -f recipe.yaml --wait --progress-jsonl

-f takes the flat YAML written by `grad runs get RUN --yaml`; flags override it.
--wait streams live metrics and prints the results and next commands.")]
    Train(Box<TrainArgs>),
    /// Serve a local Grad bundle on loopback at /v1/chat/completions
    Serve {
        /// Local .grad.tar.gz artifact
        bundle: PathBuf,
        /// Listen on this loopback port
        #[arg(long, default_value_t = 8000)]
        port: u16,
    },

    /// Manage training runs and interactive trainers
    #[command(
        alias = "run",
        after_help = "\
Examples:
  grad runs list
  grad runs list --kind interactive
  grad runs get grpo-math                   # managed run or interactive trainer (+ latest ops)
  grad runs watch grpo-math                 # live TUI for runs and interactive trainers
  grad runs view grpo-math                  # its page in the web UI (Cloud: the console)
  grad runs snapshots release grpo-math --all
  grad runs stop trn_7c2e4a91b03d5f6e8a1c2b3d --abort

Create interactive trainers and send ops from an SDK (client.trainers.create(...));
see docs/TRAINER_API.md. An idle trainer pauses ($0/hr: state saved, no GPU held)
and resumes on its next op; `grad runs stop` / `cancel` closes it and keeps its
final state as a checkpoint."
    )]
    Runs {
        #[command(subcommand)]
        action: RunsCmd,
    },

    /// Plan or start an evaluation
    #[command(
        hide = true,
        args_conflicts_with_subcommands = true,
        subcommand_negates_reqs = true,
        after_help = "\
Examples:
  grad eval --name sql-baseline --models qwen/qwen3-8b,sql-agent@latest \\
    --dataset sql-eval-holdout --rubric ./rubric.yaml --samples 4 --temperature 0.7 \\
    --baseline qwen/qwen3-8b --wait
  grad eval --models a,b --dataset holdout --plan

For listing, getting, planning or cancelling evals, use `grad evals` (`grad evals --help`).
--rubric takes a YAML/JSON list of rubric items (regex, validator, judge).
Code scorers run in your process: use the Python SDK for those."
    )]
    Eval(Box<EvalTop>),

    /// Manage and inspect evaluations
    #[command(
        hide = true,
        after_help = "\
Examples:
  grad evals plan --models qwen/qwen3-8b,sql-agent@latest --dataset sql-eval-holdout
  grad evals create --name sql-baseline --models qwen/qwen3-8b,sql-agent@latest \\
    --dataset sql-eval-holdout --rubric ./rubric.yaml --baseline qwen/qwen3-8b --wait
  grad evals list
  grad evals get eval_01J...
  grad evals failures eval_01J... --model sql-agent@latest"
    )]
    Evals {
        #[command(subcommand)]
        action: EvalsCmd,
    },

    /// Download, upload, and manage model artifacts
    #[command(alias = "artifact")]
    Artifacts {
        #[command(subcommand)]
        action: ArtifactsCmd,
    },

    /// Publish, test, and promote a model artifact
    #[command(after_help = "\
Examples:
  grad deploy ticket-triage@latest             # publish as <org>/ticket-triage, wait, promote
  grad deploy ticket-triage@2026-12-03-1 --model triage --version v2
  grad deploy run_01J9X --no-promote           # a run's artifact; test it without production traffic
  grad deploy ticket-triage@2026-12-03-1 --version v2 --smoke-state state.json
  grad deploy ticket-triage@latest --no-wait --json

REF is an artifact (NAME@VERSION or NAME@latest, which is also its id), a run (id or
name: its released artifact), or an artifact name (its latest version). The model is
named after the artifact unless --model; the version after the artifact's version
unless --version. Deploying the same artifact again returns its version and tests it
again. It waits (up to --timeout) until serving has loaded and tested the version,
then makes it the production version. In an interactive terminal, chat-capable
models open an interactive playground so you can try your model right away; press
Esc to exit and print the curl and Python instructions (pass --no-playground to
skip the playground). --smoke-state
also runs pinned inference with your JSON state and requires an API key. It
promotes only when you pass --promote and the smoke check passes.

Gradiated Cloud only: a self-hosted server trains models but doesn't serve them.")]
    Deploy(DeployArgs),

    /// Validate a deployed model's schema or router candidates
    #[command(after_help = "\
Examples:
  grad check support-triage --schema triage.schema.json      # the production version
  grad check support-triage@v3 --schema - < triage.schema.json
  grad check support-router --candidates openai/gpt-5-mini,openai/gpt-5.5 --json

The schema is your decision type as JSON Schema: Pydantic Triage.model_json_schema(),
Zod z.toJSONSchema(Triage), schemars schema_for!(Triage). Exits 5 when it differs
structurally from what the deployed version was trained on (a question, type, option
or level count); wording differences are warnings. See docs/MODEL_CONTRACTS.md.")]
    Check(CheckArgs),

    /// Inspect, update, and promote active checkpoints
    #[command(alias = "checkpoint")]
    Checkpoints {
        #[command(subcommand)]
        action: CheckpointsCmd,
    },

    /// Manage workspace API keys
    #[command(alias = "key")]
    Keys {
        #[command(subcommand)]
        action: KeysCmd,
    },

    /// View billed usage summary and breakdown
    #[command(
        args_conflicts_with_subcommands = true,
        after_help = "\
Examples:
  grad usage                                   # this UTC month
  grad usage summary --from 2026-11-01 --to 2026-11-15
  grad usage --by day
  grad usage --by model --from 2026-10-01 --json
  grad usage list --run support-sft
  grad usage list --kind eval --from 2026-11-01 --limit 20

Periods are UTC. --from is inclusive; --to YYYY-MM-DD covers that whole day, and
an ISO 8601 timestamp (2026-11-01T09:30:00Z) is exclusive. The default period is
the current calendar month. Kinds: training (runs), trainer (trainers' ops), eval, scoring
(datasets score), labeling (a router run's labeling eval) and teacher (an
off-policy distill run's teacher answers)."
    )]
    Usage(UsageTop),

    /// Connect Langfuse, LangSmith, Hugging Face, W&B, and more
    #[command(after_help = "\
Examples:
  grad integrations add langfuse --from-env     # LANGFUSE_PUBLIC_KEY, LANGFUSE_SECRET_KEY
  grad integrations add huggingface             # prompts for the token (hidden)
  grad integrations add mlflow --host https://mlflow.internal:5000
  printf '%s' \"$WANDB_API_KEY\" | grad integrations add wandb --credentials-stdin
  grad integrations list
  grad integrations update langfuse --from-env  # rotate: resumes its paused sources
  grad integrations rm langfuse

Providers: langfuse, langsmith, braintrust, posthog, huggingface, wandb, mlflow.
Sources (`grad sources add DATASET --from NAME`), HF imports and training
loggers use an integration by name; with one integration of a provider, they
use it by default. Credentials are encrypted at rest, never shown again, and
only ever sent to the integration's host.")]
    #[command(alias = "integration")]
    Integrations {
        #[command(subcommand)]
        action: IntegrationsCmd,
    },

    /// Sync traces and feedback from connected integrations
    #[command(after_help = "\
Examples:
  grad integrations add langfuse --from-env
  grad sources add support-prod --from langfuse --schedule \"*/15 * * * *\"
  grad sources add support-prod --provider gradiated --schedule \"0 * * * *\"
  grad sources list
  grad sources sync src_01J9X --wait
  grad sources sync src_01J9X --full     # reread history under the current filters

--from names an integration (`grad integrations list`); --provider alone uses
the workspace's only integration of that provider. Providers: langfuse,
langsmith, braintrust, posthog, gradiated (Cloud; no integration).
braintrust and posthog need --project.

A source feeds exactly one dataset; a dataset can have several sources.
Deleting the dataset deletes its sources. A source starts at most one sync a
minute (schedules have minute resolution). A failed sync shows in the status
and last error columns of `grad sources list` and backs the schedule off
(twice the interval per failure, at most an hour); after 10 failures in a row
the source is paused. `grad sources sync ID` or rotating its integration's
key (`grad integrations update NAME`) resumes it.")]
    #[command(alias = "source")]
    Sources {
        #[command(subcommand)]
        action: SourcesCmd,
    },

    /// Open the web UI in your browser
    #[command(after_help = "\
Examples:
  grad ui                         # the runs page
  grad --profile local ui         # the stack from `grad local up`
  grad ui --no-open               # print the URL
  grad runs view support-sft      # one run (also datasets, evals, artifacts
                                  # and checkpoints: `grad <resource> view`)
  grad artifacts view latest      # the newest of any of them

On Gradiated Cloud this opens the console, signed in by your browser's console
session. On a local or self-hosted server it opens grad's own web UI, signed in
with this profile's key: it goes once in the URL fragment, which browsers never
send to the server, and is never printed. BROWSER overrides the browser command.")]
    Ui(UiArgs),

    /// Diagnose config, auth, the local server and hardware
    #[command(after_help = "\
Examples:
  grad doctor
  grad --profile local doctor
  grad doctor --json")]
    Doctor,

    /// Generate shell completions
    #[command(
        visible_alias = "completions",
        after_help = "\
Examples:
  grad completion bash > ~/.local/share/bash-completion/completions/grad
  grad completion zsh > \"${fpath[1]}/_grad\"
  grad completion fish > ~/.config/fish/completions/grad.fish"
    )]
    Completion {
        /// The shell to complete for
        shell: clap_complete::Shell,
    },

    /// Start or manage the local server, dashboard and training worker
    #[command(args_conflicts_with_subcommands = true)]
    Local {
        /// Training device (auto, cpu, mps, cuda[:N], rocm[:N] or xpu[:N])
        #[arg(long)]
        device: Option<String>,
        /// Port for this server (default 18787)
        #[arg(long)]
        port: Option<u16>,
        #[command(subcommand)]
        action: Option<LocalCmd>,
    },

    /// Start a local OpenAI/Anthropic proxy for BYO evals
    #[command(
        hide = true,
        after_help = "\
Examples:
  grad proxy --out ./trajectories.jsonl
  grad proxy --port 8787 --system-prompt-file ./candidate.txt --out ./eval.jsonl
  grad proxy --gradiated-models qwen/qwen3-8b,sql-agent@latest --out ./compare.jsonl

Point any agent or eval harness at the printed OPENAI_BASE_URL / ANTHROPIC_BASE_URL
(or session-scoped /s/<session_id>/v1/...). Frontier BYOK headers pass through directly
with 0% markup and are never logged or written to --out."
    )]
    Proxy(ProxyArgs),

    /// Manage anonymous CLI usage telemetry
    #[command(after_help = "\
Examples:
  grad telemetry status
  grad telemetry disable
  grad telemetry enable

You can also disable telemetry with DO_NOT_TRACK=1 or GRAD_TELEMETRY_DISABLED=1.
Set GRAD_TELEMETRY_DEBUG=1 to print each event payload to stderr.")]
    Telemetry {
        #[command(subcommand)]
        action: TelemetryCmd,
    },

    /// Internal detached worker that delivers one anonymous telemetry event
    #[command(name = "__telemetry-send", hide = true)]
    InternalTelemetrySend,
}

#[derive(Subcommand, Debug)]
pub enum TelemetryCmd {
    /// Show whether anonymous telemetry is enabled and print the anonymous install ID
    Status,
    /// Enable anonymous CLI telemetry
    Enable,
    /// Disable anonymous CLI telemetry
    Disable,
}

#[derive(Args, Debug)]
pub struct DeployArgs {
    /// The artifact (NAME@VERSION, NAME@latest), a run id or name, or an artifact name
    #[arg(value_name = "REF")]
    pub reference: String,

    /// Model to publish under (default: the artifact's name); served as <org>/<model>
    #[arg(long, value_name = "NAME")]
    pub model: Option<String>,

    /// Version name (default: the artifact's version)
    #[arg(long, value_name = "NAME")]
    pub version: Option<String>,

    /// Publish and test the version without making it the production version
    #[arg(long)]
    pub no_promote: bool,

    /// Make the version production after a successful smoke check
    #[arg(long, conflicts_with = "no_promote")]
    pub promote: bool,

    /// Test the published version with a SystemOne state JSON file
    #[arg(
        long,
        value_name = "FILE",
        requires = "version",
        conflicts_with = "no_wait"
    )]
    pub smoke_state: Option<PathBuf>,

    /// Publish (and promote) once, without waiting for serving to test the version
    #[arg(long)]
    pub no_wait: bool,

    /// Seconds to wait for serving to load and test the version
    #[arg(long, value_name = "SECS", default_value_t = 900)]
    pub timeout: u64,

    /// Print usage instructions immediately without opening the interactive playground
    #[arg(long)]
    pub no_playground: bool,
}

#[derive(Args, Debug)]
pub struct CheckArgs {
    /// The deployed model: NAME (production), NAME@VERSION, or ORG/NAME[/VERSION]
    #[arg(value_name = "MODEL")]
    pub model: String,

    /// Your decision schema (or a router's candidates enum) as JSON Schema; - reads stdin
    #[arg(long, value_name = "FILE")]
    pub schema: Option<String>,

    /// A router's candidates, comma-separated
    #[arg(long, value_name = "A,B")]
    pub candidates: Option<String>,
}

#[derive(Args, Debug)]
pub struct UiArgs {
    /// No longer takes a resource: `grad <resource> view` opens one
    #[arg(hide = true)]
    pub resource: Option<String>,

    #[command(flatten)]
    pub open: OpenArgs,
}

/// How `grad ui` and `grad <resource> view` show a page.
#[derive(Args, Debug, Clone, Default)]
pub struct OpenArgs {
    /// Print the URL instead of opening a browser
    #[arg(long)]
    pub no_open: bool,
}

#[derive(Args, Debug)]
pub struct LoginArgs {
    /// Read the API key from the first line of stdin (or pass --api-key)
    #[arg(long)]
    pub api_key_stdin: bool,

    /// Save without checking the credentials against the server
    #[arg(long)]
    pub no_verify: bool,

    /// Require OAuth 2.1 login (fail if the server does not advertise OAuth metadata)
    #[arg(long, conflicts_with = "api_key_stdin")]
    pub oauth: bool,

    /// Use RFC 8628 Device Authorization Grant (ideal for SSH, remote GPUs, containers)
    #[arg(long, conflicts_with = "api_key_stdin")]
    pub device: bool,

    /// Do not open a browser automatically (uses device flow if supported, else prints the authorize URL)
    #[arg(long)]
    pub no_browser: bool,

    /// OAuth scope to request (default: server's "training offline_access")
    #[arg(long, value_name = "SCOPE")]
    pub scope: Option<String>,

    /// Explicit OAuth client_id (default "grad-cli", Gradiated Cloud's CLI client, with the device flow; an explicit client uses browser PKCE where the server offers it)
    #[arg(long, env = "GRAD_OAUTH_CLIENT_ID", value_name = "CLIENT_ID")]
    pub client_id: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum ConfigCmd {
    /// Print the resolved configuration (the key is masked)
    #[command(alias = "get")]
    Show,
    /// Print the config file path
    Path,
}

#[derive(Subcommand, Debug)]
pub enum ModelsCmd {
    /// List the server's model catalog
    #[command(alias = "ls")]
    List {
        /// Only models that support this recipe
        #[arg(long, value_name = "RECIPE")]
        recipe: Option<String>,
    },
    /// Get one catalog model
    #[command(aliases = ["show", "inspect"])]
    Get {
        /// Model id (e.g. qwen/qwen3-8b)
        model: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum DatasetsCmd {
    /// List datasets (newest first)
    #[command(alias = "ls")]
    List {
        /// Only names containing this text (any case), or this exact id
        #[arg(long, value_name = "TEXT")]
        search: Option<String>,
        #[command(flatten)]
        page: PageArgs,
    },
    /// Get one dataset
    #[command(alias = "show")]
    Get {
        /// Dataset name
        name: String,
    },
    /// Inspect a local JSONL file offline, or get a registered dataset by name
    Inspect {
        /// Local path (./data.jsonl) or registered dataset name
        input: String,
    },
    /// Validate local JSONL offline, optionally checking recipe compatibility
    Validate {
        /// Path to a local JSONL file
        file: PathBuf,
        /// Run the training planner for this recipe after schema validation
        #[arg(long)]
        recipe: Option<String>,
        /// Check against this model instead of the recipe default
        #[arg(long, requires = "recipe")]
        model: Option<String>,
    },
    /// Preview local JSONL examples and estimated training tokens offline
    Preview {
        /// Path to a local JSONL file
        file: PathBuf,
        /// Recipe used to estimate tokens
        #[arg(long, default_value = "sft")]
        recipe: String,
        /// Model for the training template and token estimate
        #[arg(long)]
        model: Option<String>,
        /// Number of examples to read (1–100)
        #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u32).range(1..=100))]
        limit: u32,
    },
    /// Score local traces for training readiness and find PII, offline
    #[command(after_help = "\
Examples:
  grad datasets readiness ./traces.jsonl
  grad datasets readiness ./traces.jsonl --redact ./traces.redacted.jsonl

Counts distinct prompts against rough per-stage targets (50 eval, 300 SFT,
1000 RL), checks that scores contain both passes and failures, and flags
likely emails, phone numbers, card numbers, IPv4 addresses and API keys.
Matched values are never printed. --redact writes a copy with typed
placeholders such as <EMAIL>. Pattern matching is a first pass, not a
guarantee: review the output before sharing it.")]
    Readiness {
        /// Path to a local JSONL file
        file: PathBuf,
        /// Write a copy with detected PII replaced by placeholders
        #[arg(long, value_name = "OUT")]
        redact: Option<PathBuf>,
    },
    /// List dataset versions, their readiness and the changes that produced them
    Versions {
        /// Dataset name
        name: String,
        #[command(flatten)]
        page: PageArgs,
    },
    /// Open this dataset in the web UI
    #[command(after_help = "\
Examples:
  grad datasets view support-prod
  grad datasets view latest                  # the newest dataset
  grad dataset view support-prod --no-open   # print the URL

`latest` opens the newest dataset, unless a dataset is actually named `latest`.

On Gradiated Cloud this opens the console page the server links to (its
`console_url`), signed in by your browser's console session. On a local or
self-hosted server it opens grad's own web UI, signed in with this profile's key.")]
    View {
        /// Dataset name, or `latest` for the newest
        name: String,
        #[command(flatten)]
        open: OpenArgs,
    },
    /// Create an empty dataset
    Create {
        /// Dataset name
        name: String,
    },
    /// Delete a dataset and its versions (fails while runs, evals, sources, or active imports use it)
    #[command(aliases = ["remove", "rm"])]
    Delete {
        /// Dataset name
        name: String,
    },
    /// Push a JSONL file of records (streamed in batches; each batch appends a version)
    #[command(after_help = "Example:\n  grad datasets push support-sft ./train.jsonl")]
    Push {
        /// Dataset name (created if missing)
        name: String,
        /// JSONL file, one record per line
        file: PathBuf,
        /// Records per request
        #[arg(long, default_value_t = 1000)]
        batch_size: usize,
    },
    /// Page through the merged records in a dataset version
    #[command(after_help = "\
Examples:
  grad datasets records support-prod --table --limit 20
  grad datasets records support-prod --version 3 --cursor CURSOR --json

Without --table or --json, prints one JSON record per line.")]
    Records {
        /// Dataset name
        name: String,
        /// Dataset version (default: latest ready, or the cursor's version)
        #[arg(long)]
        version: Option<u64>,
        /// Show record IDs, sources and scores without printing prompt content
        #[arg(long)]
        table: bool,
        #[command(flatten)]
        page: PageArgs,
    },
    /// Inspect one dataset record by ID
    Record {
        /// Dataset name
        name: String,
        /// Record ID from `grad datasets records`
        id: String,
        /// Dataset version (default: latest ready)
        #[arg(long)]
        version: Option<u64>,
        /// Include original provider payloads, when available
        #[arg(long)]
        raw: bool,
    },
    /// Preview chat-template rendering and loss masks
    Render(RenderArgs),
    /// Import a local file, Hugging Face dataset, or built-in benchmark
    Import {
        #[command(subcommand)]
        source: DatasetImportCmd,
    },
    /// List, inspect, and wait on dataset import jobs
    Imports {
        #[command(subcommand)]
        action: ImportsCmd,
    },
    /// Score each record's own answer with a rubric (billed like an eval); the scores become the next version
    #[command(after_help = "\
Records that already have every score are skipped. Rubric files hold regex, validator and judge
items (code scorers need an SDK). Example:
  grad datasets score support-prod --rubric ./judge.yaml --wait")]
    Score {
        /// Dataset name
        dataset: String,
        /// Rubric file: YAML/JSON list of items (regex, validator, judge)
        #[arg(long, value_name = "FILE")]
        rubric: PathBuf,
        /// Dataset version to score (default: latest)
        #[arg(long)]
        version: Option<i64>,
        /// Scoring job name (default: <dataset>-score)
        #[arg(long, alias = "job-name")]
        name: Option<String>,
        /// Score at most this many records
        #[arg(long)]
        limit: Option<i64>,
        /// Wait until the scores are in the dataset
        #[arg(long)]
        wait: bool,
        /// Give up waiting after this many seconds
        #[arg(long, value_name = "SECS", default_value_t = 86_400)]
        timeout: u64,
        /// Idempotency-Key: rerunning with the same key returns the job it created
        #[arg(long, value_name = "KEY")]
        idempotency_key: Option<String>,
    },
    /// Save a filtered view of a dataset (server-side; re-running costs nothing)
    #[command(after_help = "\
Example:
  grad datasets filter support-prod --score 'resolved>=0.8' --created-after 2026-11-01")]
    Filter {
        /// Dataset name
        dataset: String,
        /// Score condition NAME<OP>VALUE with OP one of >=, <=, >, <, ==, != (repeatable)
        #[arg(long = "score", value_name = "COND")]
        scores: Vec<String>,
        /// Exact metadata match KEY=VALUE (repeatable)
        #[arg(long = "metadata", value_name = "KEY=VALUE")]
        metadata: Vec<String>,
        /// Records whose timestamp is at or after this time (RFC 3339 or YYYY-MM-DD)
        #[arg(long)]
        created_after: Option<String>,
        /// Records whose timestamp is before this time
        #[arg(long)]
        created_before: Option<String>,
        /// Keep only these record ids, comma-separated
        #[arg(long, value_delimiter = ',')]
        ids: Vec<String>,
        /// Source version (default: latest)
        #[arg(long)]
        version: Option<i64>,
        /// View name (default: <dataset>-f-<hash of the filter>)
        #[arg(long, alias = "view")]
        name: Option<String>,
        /// Keep a deterministic random sample of this many matching records
        #[arg(long, value_name = "N")]
        sample: Option<i64>,
        /// Seed of the sample (the same seed picks the same records)
        #[arg(long, requires = "sample")]
        seed: Option<i64>,
    },
    /// Export a dataset version to a file
    #[command(visible_alias = "export")]
    #[command(after_help = "\
Examples:
  grad datasets download support-prod                       # ./support-prod.jsonl
  grad datasets download support-prod -o prod.jsonl.gz      # kept gzip-compressed
  grad datasets export support-prod --format csv -o prod.csv
  grad datasets download support-prod --format parquet -o prod/

A CSV contains columns for common record fields and a complete record_json column.
A Parquet export of several files is written as a directory of part-NNNNN.parquet files.")]
    Download {
        /// Dataset name
        name: String,
        /// Output path (default: ./<name>.<format>)
        #[arg(short, long, value_name = "PATH")]
        output: Option<PathBuf>,
        /// jsonl (gzip-compressed when the path ends in .gz), parquet, or csv
        #[arg(long, default_value = "jsonl", value_parser = ["jsonl", "parquet", "csv"])]
        format: String,
        /// Dataset version (default: the latest ready version)
        #[arg(long)]
        version: Option<i64>,
        /// Include original provider payloads in the export
        #[arg(long)]
        raw: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum DatasetImportCmd {
    /// Upload and import a local trace file (JSONL, JSON or Parquet)
    #[command(after_help = "\
Example:
  grad datasets import file ./support_traces.jsonl --dataset support-prod")]
    File(ImportArgs),
    /// Import a Hugging Face dataset (pulled by the trainer worker)
    #[command(after_help = "\
Examples:
  grad datasets import hf HuggingFaceH4/ultrachat_200k --split train_sft --limit 2000 --name ultrachat
  grad datasets import hf org/custom --column system=sys --column prompt=data.question --column completion=data.answer

When --column is omitted, standard ShareGPT/OpenHermes (`conversations`), Alpaca (`instruction`/`input`/`output`),
and QA/Math (`question`/`answer`, `problem`/`solution`) layouts are auto-detected alongside native grad fields.
Supported --column fields: messages, system, prompt, completion, input, output, chosen, rejected, answer,
expected_output, tools, query, positive, negatives, scores, label, id, group_id, session_id (dotted paths allowed).")]
    Hf {
        /// Hugging Face repo (owner/name)
        repo: String,
        /// Target dataset name (default: the repo name)
        #[arg(long)]
        name: Option<String>,
        /// Split to import
        #[arg(long)]
        split: Option<String>,
        /// Dataset config/subset
        #[arg(long)]
        config: Option<String>,
        /// Git revision
        #[arg(long)]
        revision: Option<String>,
        /// Import at most this many rows
        #[arg(long)]
        limit: Option<i64>,
        /// Map a field to a column or dotted path (e.g. --column prompt=data.question, --column system=sys, --column label=is_good; repeatable)
        #[arg(long = "column", value_name = "FIELD=COLUMN")]
        columns: Vec<String>,
        /// Preserve a column (or dotted path) in record.metadata as KEY=COLUMN (repeatable)
        #[arg(long = "metadata-column", value_name = "KEY=COLUMN")]
        metadata_columns: Vec<String>,
        /// Preserve all unmapped Hugging Face columns in record.metadata
        #[arg(long)]
        keep_extra_metadata: bool,
        /// Hugging Face integration whose token reads gated or private datasets
        /// (default: the workspace's only huggingface integration, else public access)
        #[arg(long, value_name = "NAME")]
        integration: Option<String>,
        #[command(flatten)]
        wait: ImportWaitArgs,
    },
    /// Import a built-in benchmark at a pinned revision (evals on it default to its answer check)
    #[command(after_help = "\
Benchmarks: gsm8k, mmlu, mmlu_pro, arc_challenge, arc_easy, hellaswag, winogrande, truthfulqa_mc1, boolq, openbookqa, commonsense_qa, math500, ifeval. Example:
  grad datasets import benchmark gsm8k --limit 200")]
    Benchmark {
        /// Built-in benchmark name (e.g. gsm8k, mmlu, mmlu_pro, arc_challenge, arc_easy, hellaswag, winogrande, truthfulqa_mc1, boolq, openbookqa, commonsense_qa, math500, ifeval)
        benchmark: String,
        /// Import the first N problems (the same ones every time)
        #[arg(long)]
        limit: Option<i64>,
        /// Target dataset name (default: <benchmark>-<limit>, or <benchmark>)
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        wait: ImportWaitArgs,
    },
}

#[derive(Args, Debug, Clone)]
pub struct ImportWaitArgs {
    /// Return as soon as the import job is queued
    #[arg(long)]
    pub no_wait: bool,
    /// Give up waiting after this many seconds (the job keeps running)
    #[arg(long, value_name = "SECS", default_value_t = 3600)]
    pub timeout: u64,
}

#[derive(Args, Debug)]
pub struct ImportArgs {
    /// File to upload (JSONL, JSON or Parquet)
    pub file: PathBuf,
    /// Target dataset (created if missing)
    #[arg(long)]
    pub dataset: String,
    /// File format (auto, jsonl, json, parquet) or parser name (otel, langfuse, ...)
    #[arg(long)]
    pub format: Option<String>,
    /// Parser name, when --format is the file format
    #[arg(long)]
    pub connector: Option<String>,
    #[command(flatten)]
    pub wait: ImportWaitArgs,
}

#[derive(Subcommand, Debug)]
pub enum ImportsCmd {
    /// List import jobs (newest first)
    #[command(alias = "ls")]
    List {
        /// Only these statuses, comma-separated: queued, running, completed, failed
        #[arg(long, value_name = "STATUS", value_delimiter = ',')]
        status: Vec<String>,
        /// Only imports into this dataset
        #[arg(long)]
        dataset: Option<String>,
        #[command(flatten)]
        page: PageArgs,
    },
    /// Get one import job
    #[command(aliases = ["status", "show", "inspect"])]
    Get {
        /// Import job id
        id: String,
    },
    /// Wait for an import job to finish
    Wait {
        /// Import job id
        id: String,
        /// Give up after this many seconds
        #[arg(long, value_name = "SECS", default_value_t = 3600)]
        timeout: u64,
    },
}

#[derive(Args, Debug)]
pub struct RenderArgs {
    /// Dataset name
    pub name: String,
    /// Base model whose chat template is used (default: server default)
    #[arg(long)]
    pub model: Option<String>,
    /// Which assistant turns are trained
    #[arg(long, value_parser = ["last", "all_assistant"])]
    pub train_on: Option<String>,
    /// Thinking mode
    #[arg(long, value_parser = ["auto", "on", "off"])]
    pub thinking: Option<String>,
    /// Keep reasoning/thinking blocks in rendered assistant turns
    #[arg(long)]
    pub preserve_thinking: bool,
    /// Records to render (1-20)
    #[arg(long, default_value_t = 3)]
    pub limit: i64,
}

#[derive(Args, Debug, Default, Clone)]
#[command(allow_negative_numbers = true)]
pub struct RunSpecArgs {
    /// Run config YAML (as written by `grad runs get RUN --yaml`)
    #[arg(short = 'f', long = "file", value_name = "FILE")]
    pub file: Option<PathBuf>,
    /// Dataset to train on
    #[arg(long)]
    pub dataset: Option<String>,
    /// Run name (also the artifact name)
    #[arg(long)]
    pub name: Option<String>,
    /// Recipe: sft, dpo, router, decision-model, cartridge, embedding, distill, reward-model, grpo
    #[arg(long)]
    pub recipe: Option<String>,
    /// Base model (default: the recipe's default)
    #[arg(long)]
    pub model: Option<String>,
    /// Router candidate models, comma-separated (default: discovered from the data)
    #[arg(long, value_delimiter = ',')]
    pub models: Option<Vec<String>>,
    /// Learning rate: "auto" or a number
    #[arg(long)]
    pub lr: Option<String>,
    /// Multiplier on the auto learning rate
    #[arg(long)]
    pub lr_scale: Option<f64>,
    /// Passes over the training split
    #[arg(long)]
    pub epochs: Option<u32>,
    /// Examples per optimizer step
    #[arg(long)]
    pub batch_size: Option<u32>,
    /// LoRA rank
    #[arg(long)]
    pub adapter_rank: Option<u32>,
    /// Which assistant turns are trained
    #[arg(long, value_parser = ["last", "all_assistant"])]
    pub train_on: Option<String>,
    /// Thinking mode for the chat template
    #[arg(long, value_parser = ["auto", "on", "off"])]
    pub thinking: Option<String>,
    /// DPO beta
    #[arg(long)]
    pub beta: Option<f64>,
    /// Router: largest acceptable quality drop vs. the fallback
    #[arg(long)]
    pub max_quality_drop: Option<f64>,
    /// Cartridge: file with the document to compress (distill: a document only the teacher reads)
    #[arg(long, value_name = "FILE")]
    pub context_file: Option<PathBuf>,
    /// Distill and cartridge: the model to learn from (distill off-policy also takes NAME@VERSION)
    #[arg(long)]
    pub teacher: Option<String>,
    /// Distill: on-policy (the student writes, the teacher scores) or off-policy (train on the teacher's answers)
    #[arg(long, value_parser = ["on-policy", "off-policy"])]
    pub rollout: Option<String>,
    /// Distill: longest answer per prompt (on-policy default: sized from your records)
    #[arg(long, requires = "rollout")]
    pub max_new_tokens: Option<u32>,
    /// Reward model: a score name in [0, 1] on your records to also train pointwise
    #[arg(long, value_name = "SCORE", conflicts_with = "rubric")]
    pub score: Option<String>,
    /// Router, decision, reward: a score name already on your records (`resolved`),
    /// or a YAML/JSON rubric file (judges and validators; see `grad evals create --rubric`)
    #[arg(long, value_name = "NAME|FILE")]
    pub rubric: Option<String>,
    /// Cartridge: number of trained prefix tokens
    #[arg(long)]
    pub num_tokens: Option<u32>,
    /// Embedding: pooling strategy (mean, cls, last_token)
    #[arg(long, value_parser = ["mean", "cls", "last_token"])]
    pub pool: Option<String>,
    /// Embedding / cartridge: contrastive or distillation temperature (positive float)
    #[arg(long, value_name = "FLOAT")]
    pub temp: Option<f64>,
    /// GRPO: deterministic reward validator (default: exact_match)
    #[arg(long, value_parser = ["exact_match", "contains", "math", "math_equivalence", "final_number", "choice", "json", "json_valid", "non_empty", "regex"])]
    pub validator: Option<String>,
    /// GRPO: regular expression pattern when --validator regex is used
    #[arg(long, value_name = "REGEX")]
    pub validator_pattern: Option<String>,
    /// GRPO: optional system prompt prepended to every prompt
    #[arg(long, value_name = "TEXT")]
    pub system_prompt: Option<String>,
    /// GRPO: completions sampled per prompt in each rollout group (default: 8, min: 2)
    #[arg(long)]
    pub group_size: Option<u32>,
    /// GRPO: maximum generated tokens per completion (default: 1024)
    #[arg(long)]
    pub max_tokens: Option<u32>,
    /// GRPO: rollout sampling temperature in (0, 2] (default: 1.0)
    #[arg(long, value_name = "FLOAT")]
    pub temperature: Option<f64>,
    /// GRPO: group advantage estimator (group_std, dr_grpo, rloo)
    #[arg(long, value_parser = ["group_std", "dr_grpo", "rloo"])]
    pub advantage: Option<String>,
    /// GRPO: KL penalty coefficient against initial/base weights (default: 0.04)
    #[arg(long, value_name = "FLOAT")]
    pub kl_coef: Option<f64>,
    /// GRPO: lower importance-ratio clip epsilon (default: 0.2)
    #[arg(long, value_name = "FLOAT")]
    pub clip_low: Option<f64>,
    /// GRPO: upper importance-ratio clip epsilon (default: 0.2; e.g. 0.28 for DAPO)
    #[arg(long, value_name = "FLOAT")]
    pub clip_high: Option<f64>,
    /// GRPO: skip zero-variance rollout groups (true or false; default: true)
    #[arg(long, value_name = "BOOL")]
    pub skip_zero_var: Option<bool>,
    /// GRPO: maximum number of optimizer steps
    #[arg(long)]
    pub max_steps: Option<u32>,
    /// Held-out split strategy
    #[arg(long, value_parser = ["by_session", "by_group", "random"])]
    pub split: Option<String>,
    /// Fraction of records held out for eval
    #[arg(long)]
    pub eval_fraction: Option<f64>,
    /// Stop the run (status stopped_budget) once it has cost this much
    #[arg(long, alias = "max-cost", value_name = "USD")]
    pub max_cost_usd: Option<f64>,
    /// Set any recipe parameter, e.g. --set warmup=0.05 or --set adapter.merge_on_export=true (repeatable)
    #[arg(long = "set", value_name = "KEY=VALUE")]
    pub set: Vec<String>,
}

#[derive(Args, Debug, Default)]
#[command(allow_negative_numbers = true)]
pub struct TrainArgs {
    /// Train synchronously on a local JSONL file or hf:// dataset without a server
    #[arg(long, visible_alias = "local", conflicts_with_all = ["idempotency_key", "progress_jsonl", "max_cost_usd", "timeout", "cloud"])]
    pub direct: bool,
    /// Use the Cloud profile and refuse a non-Cloud endpoint
    #[arg(long)]
    pub cloud: bool,
    /// Train an SFT adapter with a frozen 4-bit NF4 base on CUDA
    #[arg(long, requires = "direct")]
    pub qlora: bool,
    /// Continue a direct run from its last checkpoint in a new run directory
    #[arg(
        long,
        requires = "direct",
        conflicts_with = "plan",
        value_name = "RUN_DIR"
    )]
    pub resume: Option<PathBuf>,
    /// Training device on this host (auto, cpu, mps, cuda[:N] or rocm[:N])
    #[arg(long, requires = "direct")]
    pub device: Option<String>,
    /// Also export the completed direct run into its run directory
    #[arg(long, requires = "direct", conflicts_with = "plan", value_enum)]
    pub export: Option<ExportFormat>,
    #[command(flatten)]
    pub spec: RunSpecArgs,
    /// Idempotency-Key: rerunning with the same key returns the run it created
    #[arg(long, value_name = "KEY")]
    pub idempotency_key: Option<String>,
    /// Only plan: resolve defaults and estimate cost ($0)
    #[arg(long, alias = "dry-run")]
    pub plan: bool,
    /// Wait for the run, streaming live metrics
    #[arg(long)]
    pub wait: bool,
    /// Stream one JSON record per line on stdout (requires --wait)
    #[arg(long, requires = "wait", conflicts_with_all = ["json", "plan"])]
    pub progress_jsonl: bool,
    /// Give up waiting after this many seconds (the run keeps going)
    #[arg(long, value_name = "SECS", default_value_t = 86_400)]
    pub timeout: u64,
}

/// Which kinds of runs to include in `grad runs list`.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunListKind {
    /// Both managed runs and interactive training sessions
    #[default]
    All,
    /// Managed recipe runs (`run_...`) only
    Managed,
    /// Interactive trainer sessions (`trn_...`) only
    Interactive,
}

#[derive(Subcommand, Debug)]
pub enum RunsCmd {
    /// Plan a training run: resolve defaults and estimate cost ($0)
    #[command(after_help = "\
Examples:
  grad runs plan --dataset support-prod --name support-router --recipe router
  grad runs plan -f recipe.yaml")]
    Plan(Box<RunSpecArgs>),
    /// Create and enqueue a training run (pass --plan to estimate cost without starting)
    #[command(after_help = "\
Examples:
  grad runs create --dataset support-prod --name support-router --recipe router --wait
  grad runs create --dataset support-prod --name support-router --recipe router --plan
  grad runs create -f recipe.yaml --set lr_scale=0.5 --wait")]
    Create(Box<TrainArgs>),
    /// List managed runs and interactive training sessions (newest first)
    #[command(
        alias = "ls",
        after_help = "\
Examples:
  grad runs list
  grad runs list --kind interactive
  grad runs list --samples
  grad runs list --status failed,cancelled
  grad runs list --search support --limit 5"
    )]
    List {
        /// Which kinds to include: all, managed, interactive
        #[arg(long, value_enum, default_value_t = RunListKind::All)]
        kind: RunListKind,
        /// Include ephemeral `mode="sample"` interactive sessions (Playground / sampler)
        #[arg(long)]
        samples: bool,
        /// Only these statuses, comma-separated: queued, running, paused, completed, failed, cancelled, stopped_budget, stopped_balance
        #[arg(long, value_name = "STATUS", value_delimiter = ',')]
        status: Vec<String>,
        /// Only names containing this text (any case), or this exact id
        #[arg(long, value_name = "TEXT")]
        search: Option<String>,
        #[command(flatten)]
        page: PageArgs,
    },
    /// Count runs per status (optionally of the runs --search matches)
    Counts {
        /// Only names containing this text (any case), or this exact id
        #[arg(long, value_name = "TEXT")]
        search: Option<String>,
    },
    /// Get a managed run (`run_...`) or interactive trainer (`trn_...`); `--yaml` prints a managed run as `grad train -f` YAML
    #[command(
        aliases = ["inspect", "show"],
        after_help = "\
Examples:
  grad runs get run_01J9X
  grad runs get run_01J9X --json
  grad runs get run_01J9X --yaml > recipe.yaml
  grad runs get trn_7c2e4a91b03d5f6e8a1c2b3d
  grad runs plan -f recipe.yaml"
    )]
    Get {
        /// Run (`run_...`) or interactive trainer (`trn_...`) id or name
        run: String,
        /// Print the resolved run config as `grad train -f` YAML (managed runs only)
        #[arg(long)]
        yaml: bool,
        /// For interactive trainers (`trn_...`): how many of the latest ops to list (0 for none; at most 200)
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(0..=200))]
        ops: Option<u32>,
    },
    /// Open this run in the web UI
    #[command(after_help = "\
Examples:
  grad runs view support-sft
  grad runs view latest                 # the newest run or interactive trainer
  grad run view trn_7c2e4a91b03d5f6e8a1c2b3d
  grad runs view run_01J9X --no-open    # print the URL

`latest` is the newest that `grad runs list` shows; a run named `latest` opens by its id.

On Gradiated Cloud this opens the console page the server links to (its
`console_url`), signed in by your browser's console session. On a local or
self-hosted server it opens grad's own web UI, signed in with this profile's key.")]
    View {
        /// Run (`run_...`) or interactive trainer (`trn_...`) id or name (a shared name opens the newest), or `latest` for the newest
        run: String,
        #[command(flatten)]
        open: OpenArgs,
    },
    /// Find a run's released artifact and its Gradiated Cloud deployment versions (read-only)
    Deployments {
        /// Managed run id or name
        run: String,
        /// Look up a custom deployed model name (repeat for multiple names)
        #[arg(long, value_name = "NAME", conflicts_with = "all_models")]
        model: Vec<String>,
        /// Search the workspace's deployed models for this artifact
        #[arg(long)]
        all_models: bool,
    },
    /// Inspect held-out router predictions and decision answers
    #[command(after_help = "\
Pages contain up to 50 examples by default. Use --limit (1 to 500) and pass
the returned next_cursor to --cursor with the same filters.

Examples:
  grad runs examples RUN --fold report --filter disagree --limit 10
  grad runs examples RUN --filter wrong --question category --class billing --json
  grad runs examples RUN --id EXAMPLE_ID --json")]
    Examples(RunExamplesArgs),
    /// Print step metrics; --follow streams them live
    #[command(alias = "logs")]
    Metrics {
        /// Run id or run name
        run: String,
        /// Stream new metrics until the run finishes
        #[arg(long, short = 'f')]
        follow: bool,
        /// Only steps after this one
        #[arg(long)]
        after_step: Option<i64>,
    },
    /// Follow a managed run or interactive trainer live: full-screen on a terminal, plain lines otherwise
    #[command(after_help = "\
Keys: q detach (keeps going on the server), c cancel (managed runs), l event log, ? help.
Use --plain or GRAD_NO_TUI=1 for line output.

For headless clients:
  grad runs watch run_01J9X --progress-jsonl

The stream starts with a snapshot. Managed runs then emit lifecycle events;
interactive trainers emit updated snapshots. The watch ends with a result or error.")]
    Watch {
        /// Run (`run_...`) or interactive trainer (`trn_...`) id or name
        run: String,
        /// Stream one JSON record per line on stdout for headless clients
        #[arg(long, conflicts_with = "json")]
        progress_jsonl: bool,
        /// Give up after this many seconds
        #[arg(long, value_name = "SECS", default_value_t = 86_400)]
        timeout: u64,
    },
    /// Print a run's lifecycle events (phases, metrics, checkpoints, attempts, warnings); --follow streams them
    #[command(after_help = "Example:
  grad runs events support-sft --follow")]
    Events {
        /// Run id or run name
        run: String,
        /// Stream new events until the run finishes
        #[arg(long, short = 'f')]
        follow: bool,
        /// Events per page (without --follow)
        #[arg(long)]
        limit: Option<i64>,
    },
    /// Wait for a managed run or interactive trainer to finish
    Wait {
        /// Run (`run_...`) or interactive trainer (`trn_...`) id or name
        run: String,
        /// Stream one JSON record per line on stdout while waiting
        #[arg(long, conflicts_with = "json")]
        progress_jsonl: bool,
        /// Give up after this many seconds
        #[arg(long, value_name = "SECS", default_value_t = 86_400)]
        timeout: u64,
    },
    /// Cancel a managed run or close an interactive trainer
    #[command(alias = "stop")]
    Cancel {
        /// Run (`run_...`) or interactive trainer (`trn_...`) id or name (a name must match one active run or open trainer)
        run: String,
        /// When several active runs or open trainers share the name, stop the newest
        #[arg(long)]
        latest: bool,
        /// For interactive trainers (`trn_...`): fail pending ops (trainer_closed) instead of running them
        #[arg(long)]
        abort: bool,
    },
    /// Resume a stopped, failed or cancelled run from its latest checkpoint
    #[command(after_help = "Example (a run that stopped at its cap):
  grad runs resume support-sft --max-cost-usd 40 --wait")]
    Resume {
        /// Run id or run name (a name must match one resumable run)
        run: String,
        /// When several resumable runs share the name, resume the newest
        #[arg(long)]
        latest: bool,
        /// New cost cap (needed to resume a stopped_budget run)
        #[arg(long, alias = "max-cost", value_name = "USD")]
        max_cost_usd: Option<f64>,
        /// Wait for the resumed run, streaming metrics
        #[arg(long)]
        wait: bool,
        /// Stream one JSON record per line on stdout (requires --wait)
        #[arg(long, requires = "wait", conflicts_with = "json")]
        progress_jsonl: bool,
        /// Give up waiting after this many seconds (the run keeps going)
        #[arg(long, value_name = "SECS", default_value_t = 86_400)]
        timeout: u64,
    },
    /// List a run's checkpoints
    Checkpoints {
        /// Run id or run name
        run: String,
        #[command(flatten)]
        page: PageArgs,
    },
    /// List or release an interactive trainer's sampling snapshots
    Snapshots {
        #[command(subcommand)]
        action: RunSnapshotsCmd,
    },
    /// Promote a checkpoint into a new immutable artifact (canonical: `grad checkpoints promote`)
    #[command(
        hide = true,
        after_help = "Example (pick a checkpoint id from `grad runs checkpoints RUN`):
  grad checkpoints promote ckpt_3f9c0a1b2c3d4e5f60718293 --name support-sft-step-400"
    )]
    Promote {
        /// Checkpoint id
        checkpoint: String,
        /// Artifact name (default: the run name)
        #[arg(long)]
        name: Option<String>,
    },
}

#[derive(Args, Debug)]
pub struct RunExamplesArgs {
    /// Managed run id or name
    pub run: String,
    /// Case-insensitive text in a message or the dataset record id
    #[arg(long, value_name = "TEXT")]
    pub search: Option<String>,
    /// Router verdict or decision accuracy filter
    #[arg(long, value_parser = ["all", "disagree", "cheap", "strong", "quality_lost", "wrong", "low_confidence"], long_help = "Router: disagree (pick differs from oracle), cheap (offloaded), strong (sent to fallback), quality_lost. Decision: wrong, low_confidence (below 60%).")]
    pub filter: Option<String>,
    /// Router pick: keep only examples sent to this model
    #[arg(long, value_name = "MODEL")]
    pub pick: Option<String>,
    /// Decision question: keep examples that answered it
    #[arg(long, value_name = "NAME")]
    pub question: Option<String>,
    /// Only examples whose label for --question equals this value
    #[arg(long, value_name = "LABEL", requires = "question")]
    pub class: Option<String>,
    /// Select the tuning (selection) or final evaluation (report) fold
    #[arg(long, value_parser = ["selection", "report"])]
    pub fold: Option<String>,
    /// Show one example by its ID, with complete recorded messages
    #[arg(long, visible_alias = "example", value_name = "EXAMPLE_ID", conflicts_with_all = ["search", "filter", "pick", "question", "fold", "limit", "cursor"])]
    pub id: Option<String>,
    #[command(flatten)]
    pub page: PageArgs,
}

#[derive(Subcommand, Debug)]
pub enum CheckpointsCmd {
    /// Get an active checkpoint by id
    #[command(aliases = ["show", "inspect"])]
    Get {
        /// Checkpoint id
        checkpoint: String,
    },
    /// Open this checkpoint in the web UI
    #[command(after_help = "\
Examples:
  grad checkpoints view ckpt_3f9c0a1b2c3d4e5f60718293
  grad checkpoints view support-sft@latest   # that run's newest checkpoint
  grad checkpoints view latest               # the newest run's newest checkpoint

`latest` looks at the newest managed run only; it fails if that run has no
checkpoints yet.

On Gradiated Cloud this opens the console page the server links to (its
`console_url`), signed in by your browser's console session. On a local or
self-hosted server it opens grad's own web UI, signed in with this profile's key.")]
    View {
        /// Checkpoint id, RUN@latest (a run id or name), or `latest`
        checkpoint: String,
        #[command(flatten)]
        open: OpenArgs,
    },
    /// Update an active checkpoint's TTL (or make it permanent) and/or metadata
    #[command(after_help = "Examples:
  grad checkpoints update ckpt_3f9c0a1b2c3d4e5f60718293 --ttl-s 86400
  grad checkpoints update ckpt_3f9c0a1b2c3d4e5f60718293 --permanent --metadata '{\"stage\":\"gold\"}'")]
    Update {
        /// Checkpoint id
        checkpoint: String,
        /// New TTL in seconds (300 to 7776000) from now
        #[arg(long, value_name = "SECS", conflicts_with = "permanent")]
        ttl_s: Option<u32>,
        /// Remove expiry so the checkpoint is kept permanently
        #[arg(long)]
        permanent: bool,
        /// Replacement user metadata JSON object (at most 16 KiB)
        #[arg(long, value_name = "JSON")]
        metadata: Option<String>,
    },
    /// Promote a checkpoint into a new immutable artifact
    Promote {
        /// Checkpoint id
        checkpoint: String,
        /// Artifact name (default: the run name)
        #[arg(long)]
        name: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum RunSnapshotsCmd {
    /// List pending and live sampling snapshots
    #[command(alias = "ls")]
    List {
        /// Interactive trainer (`trn_...`) id or name (a name several trainers share shows the newest)
        trainer: String,
    },
    /// Release one snapshot sequence number, or every live snapshot (--all)
    Release {
        /// Interactive trainer (`trn_...`) id or name (a name several trainers share uses the newest)
        trainer: String,
        /// Snapshot sequence number to release
        seq: Option<i64>,
        /// Release all non-released snapshots on this trainer
        #[arg(long)]
        all: bool,
    },
}

#[derive(Args, Debug)]
pub struct UsageTop {
    #[command(subcommand)]
    pub action: Option<UsageCmd>,
    #[command(flatten)]
    pub summary: UsageSummaryArgs,
}

#[derive(Args, Debug, Clone, Default)]
pub struct UsagePeriodArgs {
    /// Start of the period, inclusive (UTC): YYYY-MM-DD or an ISO 8601 timestamp
    #[arg(long, value_name = "DATE")]
    pub from: Option<String>,
    /// End of the period (UTC): YYYY-MM-DD covers that whole day; a timestamp is exclusive
    #[arg(long, value_name = "DATE")]
    pub to: Option<String>,
}

#[derive(Args, Debug, Clone, Default)]
pub struct UsageSummaryArgs {
    #[command(flatten)]
    pub period: UsagePeriodArgs,
    /// Print one table grouped this way
    #[arg(long, alias = "group-by", value_parser = ["day", "week", "month", "model", "recipe", "kind"])]
    pub by: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum UsageCmd {
    /// Summarize billed usage for a period (default when no subcommand is given)
    Summary(UsageSummaryArgs),
    /// List billed rows, newest first: one per billed increment of a run or eval attempt
    #[command(
        alias = "ls",
        after_help = "\
Examples:
  grad usage list
  grad usage list --run support-sft --from 2026-11-01
  grad usage list --eval eval_01J... --json
  grad usage list --kind labeling --limit 50

--run takes a run id or name and also lists the evals the run started
(labeling, teacher answers, checkpoint evals). A name several runs or evals
share resolves to the newest, with a warning saying how many matched."
    )]
    List(UsageListArgs),
}

#[derive(Args, Debug, Clone, Default)]
pub struct UsageListArgs {
    #[command(flatten)]
    pub period: UsagePeriodArgs,
    /// Only this run or trainer's usage: a run id (`run_...`), trainer id (`trn_...`), or name
    #[arg(long, alias = "trainer")]
    pub run: Option<String>,
    /// Only this eval's usage: an eval id or name
    #[arg(long)]
    pub eval: Option<String>,
    /// Only this kind
    #[arg(long, value_parser = ["training", "trainer", "eval", "scoring", "labeling", "teacher"])]
    pub kind: Option<String>,
    #[command(flatten)]
    pub page: PageArgs,
}

#[derive(Args, Debug)]
pub struct EvalTop {
    #[command(subcommand)]
    pub action: Option<LegacyEvalCmd>,
    #[command(flatten)]
    pub run: EvalRunArgs,
}

#[derive(Args, Debug, Clone, Default)]
pub struct EvalPlanArgs {
    /// Eval name
    #[arg(long)]
    pub name: Option<String>,
    /// Models to compare, comma-separated (catalog ids or NAME@VERSION artifacts)
    #[arg(long, value_delimiter = ',', required = true)]
    pub models: Vec<String>,
    /// Dataset of held-out tasks
    #[arg(long)]
    pub dataset: String,
    /// Pin a dataset version
    #[arg(long)]
    pub dataset_version: Option<i64>,
    /// Rubric file: YAML/JSON list of items (regex, validator, judge)
    #[arg(long, value_name = "FILE")]
    pub rubric: Option<PathBuf>,
    /// Model to report deltas against
    #[arg(long)]
    pub baseline: Option<String>,
    /// Samples per task
    #[arg(long)]
    pub samples: Option<i64>,
    /// Sampling temperature
    #[arg(long)]
    pub temperature: Option<f64>,
    /// Max new tokens per sample
    #[arg(long)]
    pub max_tokens: Option<i64>,
    /// Evaluate at most this many tasks
    #[arg(long)]
    pub limit: Option<i64>,
    /// Score at or above which a task passes
    #[arg(long)]
    pub pass_threshold: Option<f64>,
    /// Gate: exit 8 when a model drops more than this against --baseline or --baseline-eval
    #[arg(long, value_name = "DROP")]
    pub max_drop: Option<f64>,
    /// Gate rule: significant (the paired 95% CI's upper bound is below -max-drop) or delta (the point estimate is)
    #[arg(long, value_parser = ["significant", "delta"], requires = "max_drop")]
    pub gate_rule: Option<String>,
    /// Compare against a completed eval: ID[@MODEL] or name:NAME[@MODEL] (the newest completed eval with that name)
    #[arg(long, value_name = "EVAL", conflicts_with = "baseline")]
    pub baseline_eval: Option<String>,
}

impl From<EvalPlanArgs> for EvalRunArgs {
    fn from(p: EvalPlanArgs) -> Self {
        EvalRunArgs {
            name: p.name,
            models: p.models,
            dataset: Some(p.dataset),
            dataset_version: p.dataset_version,
            rubric: p.rubric,
            baseline: p.baseline,
            samples: p.samples,
            temperature: p.temperature,
            max_tokens: p.max_tokens,
            limit: p.limit,
            pass_threshold: p.pass_threshold,
            max_drop: p.max_drop,
            gate_rule: p.gate_rule,
            baseline_eval: p.baseline_eval,
            ..Default::default()
        }
    }
}

#[derive(Args, Debug, Clone, Default)]
pub struct EvalRunArgs {
    /// Eval name
    #[arg(long)]
    pub name: Option<String>,
    /// Models to compare, comma-separated (catalog ids or NAME@VERSION artifacts)
    #[arg(long, value_delimiter = ',', required = true)]
    pub models: Vec<String>,
    /// Dataset of held-out tasks (optional with --env)
    #[arg(long, required_unless_present = "env")]
    pub dataset: Option<String>,
    /// Pin a dataset version
    #[arg(long)]
    pub dataset_version: Option<i64>,
    /// Rubric file: YAML/JSON list of items (regex, validator, judge)
    #[arg(long, value_name = "FILE")]
    pub rubric: Option<PathBuf>,
    /// Model to report deltas against
    #[arg(long)]
    pub baseline: Option<String>,
    /// Samples per task
    #[arg(long)]
    pub samples: Option<i64>,
    /// Sampling temperature
    #[arg(long)]
    pub temperature: Option<f64>,
    /// Max new tokens per sample
    #[arg(long)]
    pub max_tokens: Option<i64>,
    /// Evaluate at most this many tasks
    #[arg(long)]
    pub limit: Option<i64>,
    /// Score at or above which a task passes
    #[arg(long)]
    pub pass_threshold: Option<f64>,
    /// Only plan: estimate calls and cost ($0)
    #[arg(long, alias = "dry-run")]
    pub plan: bool,
    /// Wait for the eval and print the summary table
    #[arg(long)]
    pub wait: bool,
    /// Give up waiting after this many seconds
    #[arg(long, value_name = "SECS", default_value_t = 86_400)]
    pub timeout: u64,
    /// Idempotency-Key: rerunning with the same key returns the eval it created (an agent eval
    /// resumes it; default in GitHub Actions: $GITHUB_RUN_ID)
    #[arg(long, value_name = "KEY")]
    pub idempotency_key: Option<String>,
    /// Gate: exit 8 when a model drops more than this against --baseline or --baseline-eval
    #[arg(long, value_name = "DROP")]
    pub max_drop: Option<f64>,
    /// Gate rule: significant (the paired 95% CI's upper bound is below -max-drop) or delta (the point estimate is)
    #[arg(long, value_parser = ["significant", "delta"], requires = "max_drop")]
    pub gate_rule: Option<String>,
    /// Compare against a completed eval: ID[@MODEL] or name:NAME[@MODEL] (the newest completed eval with that name)
    #[arg(long, value_name = "EVAL", conflicts_with = "baseline")]
    pub baseline_eval: Option<String>,
    /// Agent eval: your environment, module:attr or path/to/env.py:attr (runs here, in ${GRAD_PYTHON:-python3})
    #[arg(long, value_name = "MODULE:ATTR", help_heading = "Agent evals (--env)")]
    pub env: Option<String>,
    /// OpenAI-compatible endpoint serving --models (ends in /v1)
    #[arg(
        long,
        value_name = "URL",
        requires = "env",
        help_heading = "Agent evals (--env)"
    )]
    pub inference_url: Option<String>,
    /// Environment variable holding the endpoint's API key
    #[arg(
        long,
        value_name = "VAR",
        requires = "env",
        help_heading = "Agent evals (--env)"
    )]
    pub inference_key_env: Option<String>,
    /// Turns per rollout at most (default: the environment's max_turns)
    #[arg(long, requires = "env", help_heading = "Agent evals (--env)")]
    pub max_turns: Option<i64>,
    /// Rollouts at once, across all models
    #[arg(long, requires = "env", help_heading = "Agent evals (--env)")]
    pub max_concurrency: Option<i64>,
    /// Environment time per rollout in seconds (waiting for the model does not count)
    #[arg(long, requires = "env", help_heading = "Agent evals (--env)")]
    pub timeout_s: Option<f64>,
    /// Exit 9 when more rollouts than this share fail (default 0.05)
    #[arg(long, requires = "env", help_heading = "Agent evals (--env)")]
    pub max_error_rate: Option<f64>,
    /// Sampling seed for reproducible rollouts
    #[arg(long, requires = "env", help_heading = "Agent evals (--env)")]
    pub seed: Option<i64>,
    /// Resume an existing agent eval by id (runs only missing cells)
    #[arg(
        long,
        value_name = "EVAL_ID",
        requires = "env",
        help_heading = "Agent evals (--env)"
    )]
    pub resume: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum EvalsCmd {
    /// Plan an evaluation: estimate tasks, model/judge calls and cost ($0)
    Plan(Box<EvalPlanArgs>),
    /// Create and enqueue an evaluation (pass --plan to estimate cost without starting)
    Create(Box<EvalRunArgs>),
    /// Get an eval and its summary
    #[command(aliases = ["status", "show", "inspect"])]
    Get {
        /// Eval id or name (the newest eval with that name)
        id: String,
        /// Also print per-scorer mean scores broken down by model
        #[arg(long)]
        by_scorer: bool,
    },
    /// Open this eval in the web UI
    #[command(after_help = "\
Examples:
  grad evals view sql-baseline
  grad evals view latest                # the newest eval
  grad eval view eval_01J9X --no-open   # print the URL

`latest` is the newest eval; an eval named `latest` opens by its id.

On Gradiated Cloud this opens the console page the server links to (its
`console_url`), signed in by your browser's console session. On a local or
self-hosted server it opens grad's own web UI, signed in with this profile's key.")]
    View {
        /// Eval id or name (the newest eval with that name), or `latest` for the newest
        id: String,
        #[command(flatten)]
        open: OpenArgs,
    },
    /// List evals (newest first)
    #[command(alias = "ls")]
    List {
        /// Only these statuses, comma-separated: queued, running, awaiting_outputs, awaiting_scores, completed, failed, cancelled
        #[arg(long, value_name = "STATUS", value_delimiter = ',')]
        status: Vec<String>,
        /// Only names containing this text (any case), or this exact id
        #[arg(long, value_name = "TEXT")]
        search: Option<String>,
        #[command(flatten)]
        page: PageArgs,
    },
    /// Wait for an eval to finish
    Wait {
        /// Eval id or name (the newest eval with that name)
        id: String,
        /// Give up after this many seconds
        #[arg(long, value_name = "SECS", default_value_t = 86_400)]
        timeout: u64,
    },
    /// Per-task results
    Results {
        /// Eval id or name (the newest eval with that name)
        id: String,
        /// Only this model
        #[arg(long)]
        model: Option<String>,
        #[command(flatten)]
        page: PageArgs,
    },
    /// Per-task outputs, scores and trajectories
    #[command(after_help = "Examples:
  grad evals outputs eval_01J... --limit 20
  grad evals outputs eval_01J... --model sql-agent@latest --failed-only")]
    Outputs {
        /// Eval id or name (the newest eval with that name)
        id: String,
        /// Only this model
        #[arg(long)]
        model: Option<String>,
        /// Only failing outputs (errored or score below the eval's pass threshold)
        #[arg(long)]
        failed_only: bool,
        #[command(flatten)]
        page: PageArgs,
    },
    /// Failing tasks, for mining into a new dataset
    #[command(after_help = "Example:
  grad evals failures EVAL_ID --threshold 0.8 --json")]
    Failures {
        /// Eval id or name (the newest eval with that name)
        id: String,
        /// Only this model
        #[arg(long)]
        model: Option<String>,
        /// Score below which a task counts as failed (default: the eval's pass threshold)
        #[arg(long)]
        threshold: Option<f64>,
        #[command(flatten)]
        page: PageArgs,
    },
    /// Cancel a queued or running eval
    Cancel {
        /// Eval id or name (the newest eval with that name)
        id: String,
    },
}

/// Hidden backwards-compatible subcommands on `grad eval` (canonical: `grad evals <cmd>`).
#[derive(Subcommand, Debug)]
pub enum LegacyEvalCmd {
    #[command(hide = true)]
    Plan(Box<EvalPlanArgs>),
    #[command(hide = true)]
    Create(Box<EvalRunArgs>),
    #[command(hide = true, aliases = ["status", "show", "inspect"])]
    Get {
        id: String,
        #[arg(long)]
        by_scorer: bool,
    },
    /// Open this eval in the web UI
    View {
        /// Eval id or name (the newest eval with that name), or `latest` for the newest
        id: String,
        #[command(flatten)]
        open: OpenArgs,
    },
    #[command(hide = true, alias = "ls")]
    List {
        #[arg(long, value_name = "STATUS", value_delimiter = ',')]
        status: Vec<String>,
        #[arg(long, value_name = "TEXT")]
        search: Option<String>,
        #[command(flatten)]
        page: PageArgs,
    },
    #[command(hide = true)]
    Wait {
        id: String,
        #[arg(long, value_name = "SECS", default_value_t = 86_400)]
        timeout: u64,
    },
    #[command(hide = true)]
    Results {
        id: String,
        #[arg(long)]
        model: Option<String>,
        #[command(flatten)]
        page: PageArgs,
    },
    #[command(hide = true)]
    Outputs {
        id: String,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        failed_only: bool,
        #[command(flatten)]
        page: PageArgs,
    },
    #[command(hide = true)]
    Failures {
        id: String,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        threshold: Option<f64>,
        #[command(flatten)]
        page: PageArgs,
    },
    #[command(hide = true)]
    Cancel { id: String },
}

impl From<LegacyEvalCmd> for EvalsCmd {
    fn from(cmd: LegacyEvalCmd) -> Self {
        match cmd {
            LegacyEvalCmd::Plan(a) => EvalsCmd::Plan(a),
            LegacyEvalCmd::Create(a) => EvalsCmd::Create(a),
            LegacyEvalCmd::Get { id, by_scorer } => EvalsCmd::Get { id, by_scorer },
            LegacyEvalCmd::View { id, open } => EvalsCmd::View { id, open },
            LegacyEvalCmd::List {
                status,
                search,
                page,
            } => EvalsCmd::List {
                status,
                search,
                page,
            },
            LegacyEvalCmd::Wait { id, timeout } => EvalsCmd::Wait { id, timeout },
            LegacyEvalCmd::Results { id, model, page } => EvalsCmd::Results { id, model, page },
            LegacyEvalCmd::Outputs {
                id,
                model,
                failed_only,
                page,
            } => EvalsCmd::Outputs {
                id,
                model,
                failed_only,
                page,
            },
            LegacyEvalCmd::Failures {
                id,
                model,
                threshold,
                page,
            } => EvalsCmd::Failures {
                id,
                model,
                threshold,
                page,
            },
            LegacyEvalCmd::Cancel { id } => EvalsCmd::Cancel { id },
        }
    }
}

#[derive(ValueEnum, Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[value(rename_all = "snake_case")]
pub enum ExportFormat {
    PeftDir,
    MergedHf,
    Gguf,
    Ollama,
}

#[derive(Subcommand, Debug)]
pub enum ArtifactsCmd {
    /// Convert a Grad bundle (file or registry reference) into a new directory
    Export {
        /// Path to a local archive or a registry artifact reference
        reference: String,
        /// Output model format
        #[arg(long, value_enum)]
        format: ExportFormat,
        /// New directory for the exported files
        #[arg(long, short)]
        output: PathBuf,
        /// llama.cpp quantization for GGUF or Ollama
        #[arg(long)]
        quant: Option<String>,
        /// Also publish the exported files to a new private Hugging Face model repo
        #[arg(long, value_name = "OWNER/REPO")]
        push_to: Option<String>,
    },
    /// List artifacts (newest first)
    #[command(alias = "ls")]
    List {
        /// Only artifacts with this name
        #[arg(long)]
        name: Option<String>,
        /// Only names containing this text (any case), or this exact id
        #[arg(long, value_name = "TEXT")]
        search: Option<String>,
        #[command(flatten)]
        page: PageArgs,
    },
    /// Get an artifact (id, NAME@VERSION or NAME@latest)
    #[command(aliases = ["inspect", "show"])]
    Get {
        /// Artifact reference
        reference: String,
    },
    /// Open this artifact in the web UI
    #[command(after_help = "\
Examples:
  grad artifacts view support-sft@latest      # that name's newest version
  grad artifacts view latest                  # the newest artifact
  grad artifact view support-sft@3 --no-open   # print the URL

An artifact named `latest` opens as `latest@VERSION` or `latest@latest`.

On Gradiated Cloud this opens the console page the server links to (its
`console_url`), signed in by your browser's console session. On a local or
self-hosted server it opens grad's own web UI, signed in with this profile's key.")]
    View {
        /// Artifact reference (id, NAME@VERSION or NAME@latest), or `latest` for the newest
        reference: String,
        #[command(flatten)]
        open: OpenArgs,
    },
    /// Download, verify and extract an artifact into a PEFT directory
    #[command(after_help = "\
Examples:
  grad artifacts download fast-diff-merge@latest --output ./fast-diff-merge
  vllm serve Qwen/Qwen3-8B --enable-lora --max-lora-rank 32 --lora-modules fast-diff-merge=./fast-diff-merge
  grad artifacts download fast-diff-merge@latest --archive ./fast-diff-merge.grad.tar.gz
  grad artifacts download fast-diff-merge@latest --url    # a presigned URL, valid 15 minutes

The bundle's SHA-256 is verified while streaming, and every file is checked
against the bundle manifest before the directory is moved into place.")]
    Download {
        /// Artifact reference (id, NAME@VERSION or NAME@latest)
        reference: String,
        /// Extract into this directory (must be new or empty unless --force)
        #[arg(long, short = 'o', value_name = "DIR")]
        output: Option<PathBuf>,
        /// Also (or only) keep the verified .grad.tar.gz here
        #[arg(long, alias = "out", value_name = "FILE")]
        archive: Option<PathBuf>,
        /// Replace an existing output directory or archive
        #[arg(long)]
        force: bool,
        /// Print a presigned URL of the bundle (valid 15 minutes) instead of downloading
        #[arg(long, conflicts_with_all = ["output", "archive", "force"])]
        url: bool,
    },
    /// Register local weights as an artifact (validated against the format spec)
    #[command(after_help = "\
Examples:
  grad artifacts upload ./my-lora --base qwen/qwen3-8b
  grad artifacts upload ./cartridge.safetensors --base qwen/qwen3-8b --format cartridge --name support-kb

PATH is a directory (tarred), a single file or a .tar.gz. An import worker
checks the files against docs/ARTIFACT_FORMATS.md and the base model's
config.json; for a PEFT LoRA that is adapter_config.json, the base model and
revision, the target modules and every tensor shape. A failure names the file
and exits with code 5. The result is a normal artifact: download it, evaluate
it, or continue training from it with --model NAME@VERSION.")]
    Upload {
        /// Directory, file or .tar.gz with the artifact's files
        path: PathBuf,
        #[command(flatten)]
        import: ArtifactImportArgs,
    },
    /// Import weights from the Hugging Face Hub (hf://owner/name[@revision])
    #[command(after_help = "\
Examples:
  grad artifacts import hf://acme/support-lora --base qwen/qwen3-8b
  grad artifacts import hf://acme/support-lora@v2 --base qwen/qwen3-8b --integration hf

The same checks as `grad artifacts upload`; the artifact pins the commit the
revision resolved to (its provenance uri).")]
    Import {
        /// hf://owner/name or hf://owner/name@revision
        uri: String,
        #[command(flatten)]
        import: ArtifactImportArgs,
        /// Hugging Face integration whose token reads gated or private repos
        /// (default: the workspace's only huggingface integration, else public access)
        #[arg(long, value_name = "NAME")]
        integration: Option<String>,
    },
    /// List artifact import jobs (newest first)
    #[command(name = "list-imports", alias = "imports")]
    ListImports {
        /// Only imports in these statuses (comma-separated: queued,running,completed,failed)
        #[arg(long, value_name = "STATUS")]
        status: Option<String>,
        #[command(flatten)]
        page: PageArgs,
    },
    /// Get an artifact import (from upload or import --no-wait): status, error, the artifact
    #[command(name = "get-import", alias = "import-status")]
    GetImport {
        /// Artifact import id
        id: String,
    },
    /// Wait for an artifact import to finish
    #[command(name = "wait-import")]
    WaitImport {
        /// Artifact import id
        id: String,
        /// Give up after this many seconds
        #[arg(long, value_name = "SECS", default_value_t = 3600)]
        timeout: u64,
    },
}

#[derive(Args, Debug)]
pub struct ArtifactImportArgs {
    /// The catalog base model the weights were trained on (`grad models list`)
    #[arg(long, alias = "base-model")]
    pub base: String,
    /// peft_lora, merged_safetensors, cartridge, encoder_safetensors, router_bundle, decision_bundle or reward_bundle
    #[arg(long, default_value = "peft_lora")]
    pub format: String,
    /// Artifact name (default: the directory, file or repo name)
    #[arg(long)]
    pub name: Option<String>,
    /// Idempotency-Key: rerunning with the same key replays the first import
    #[arg(long, value_name = "KEY")]
    pub idempotency_key: Option<String>,
    #[command(flatten)]
    pub wait: ImportWaitArgs,
}

#[derive(Subcommand, Debug)]
pub enum KeysCmd {
    /// List workspace API keys
    #[command(alias = "ls")]
    List {
        #[command(flatten)]
        page: PageArgs,
    },
    /// Get a workspace API key by id (metadata only)
    #[command(aliases = ["show", "inspect"])]
    Get {
        /// Key id
        id: String,
    },
    /// Create a scoped key (the secret is shown once)
    #[command(after_help = "\
Examples:
  grad keys create --name ci-nightly --scopes datasets:write,runs:write,artifacts:read
  grad keys create --name inference-cd --scopes artifacts:read

Scopes: admin, datasets:read, datasets:write, runs:read, runs:write,
artifacts:read, artifacts:write, integrations:read, integrations:write,
sources:read, sources:write")]
    Create {
        /// Key name
        #[arg(long)]
        name: String,
        /// Comma-separated scopes
        #[arg(long, value_delimiter = ',', required = true)]
        scopes: Vec<String>,
    },
    /// Revoke a key
    #[command(aliases = ["delete", "rm"])]
    Revoke {
        /// Key id
        id: String,
    },
}

/// Where `add` and `update` read credentials from (never argv).
#[derive(Args, Debug, Clone, Default)]
pub struct CredentialArgs {
    /// Read the credentials from the provider's own environment variables
    /// (LANGFUSE_PUBLIC_KEY/LANGFUSE_SECRET_KEY, HF_TOKEN, WANDB_API_KEY, ...)
    #[arg(long, conflicts_with = "credentials_stdin")]
    pub from_env: bool,
    /// Read the credentials from stdin: a JSON object of fields
    /// ({"public_key": "...", "secret_key": "..."}), or the bare key for a
    /// provider with one credential
    #[arg(long)]
    pub credentials_stdin: bool,
}

#[derive(Subcommand, Debug)]
pub enum IntegrationsCmd {
    /// Connect a provider, then test the connection
    #[command(
        alias = "create",
        after_help = "Without --from-env or --credentials-stdin, prompts for each credential
(hidden input). Fields per provider:
  langfuse     public key, secret key       LANGFUSE_PUBLIC_KEY, LANGFUSE_SECRET_KEY, LANGFUSE_HOST or LANGFUSE_BASE_URL
  langsmith    API key                      LANGSMITH_API_KEY, LANGSMITH_ENDPOINT
  braintrust   API key                      BRAINTRUST_API_KEY
  posthog      personal API key             POSTHOG_PERSONAL_API_KEY, POSTHOG_HOST
  huggingface  token                        HF_TOKEN
  wandb        API key                      WANDB_API_KEY, WANDB_BASE_URL
  mlflow       token (optional), --host     MLFLOW_TRACKING_TOKEN, MLFLOW_TRACKING_URI

Examples:
  grad integrations add langfuse --from-env
  grad integrations add langfuse --name langfuse-eu --host https://cloud.langfuse.com
  grad integrations add mlflow --host https://mlflow.internal:5000"
    )]
    Add {
        /// langfuse, langsmith, braintrust, posthog, huggingface, wandb or mlflow
        provider: String,
        /// Name sources, imports and loggers use (default: the provider, then PROVIDER-2, ...)
        #[arg(long)]
        name: Option<String>,
        /// The provider's base URL (default: its public host; required for mlflow)
        #[arg(long)]
        host: Option<String>,
        #[command(flatten)]
        credentials: CredentialArgs,
    },
    /// List integrations with their status and what uses them
    #[command(alias = "ls")]
    List {
        /// Only this provider's integrations
        #[arg(long)]
        provider: Option<String>,
        #[command(flatten)]
        page: PageArgs,
    },
    /// Get an integration: host, status, last error and what uses it (never its credentials)
    #[command(aliases = ["show", "inspect"])]
    Get {
        /// Integration name
        name: String,
    },
    /// Test the connection: one authenticated call to the provider
    Test {
        /// Integration name
        name: String,
    },
    /// Rotate credentials or change the host (resumes the paused sources that use it)
    #[command(
        after_help = "Credential fields left out keep their value. Without --host, --from-env
or --credentials-stdin, prompts for each credential (empty keeps it).
Changing the host needs every credential again.

Examples:
  grad integrations update langfuse --from-env
  printf '%s' '{\"secret_key\": \"...\"}' | grad integrations update langfuse --credentials-stdin"
    )]
    Update {
        /// Integration name
        name: String,
        /// New base URL
        #[arg(long)]
        host: Option<String>,
        #[command(flatten)]
        credentials: CredentialArgs,
    },
    /// Delete an integration (fails while a source, import or run uses it)
    #[command(aliases = ["delete", "remove"])]
    Rm {
        /// Integration name
        name: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum SourcesCmd {
    /// Sync a dataset from an integration
    #[command(
        alias = "create",
        after_help = "Examples:
  grad sources add support-prod --from langfuse \\
    --filter environment=production --filter has_feedback=true --schedule '*/15 * * * *'
  grad sources add support-prod --provider gradiated --schedule '0 * * * *'"
    )]
    Add {
        /// Dataset to sync into (created if missing); a source feeds one dataset
        dataset: String,
        /// The integration to read through (`grad integrations list`)
        #[arg(long = "from", value_name = "INTEGRATION")]
        integration: Option<String>,
        /// langfuse, langsmith, braintrust, posthog or gradiated; without
        /// --from, uses the workspace's only integration of this provider
        #[arg(long)]
        provider: Option<String>,
        /// Provider project (required for braintrust and posthog)
        #[arg(long)]
        project: Option<String>,
        /// Five-field UTC cron (at most once a minute); without it the source syncs only on request
        #[arg(long, value_name = "CRON")]
        schedule: Option<String>,
        /// Filter KEY=VALUE (VALUE may be JSON; repeatable): tags, environment, model,
        /// version, release, name, user_id, session_id, metadata, from, to, has_feedback,
        /// min_score (langsmith also filter)
        #[arg(long = "filter", value_name = "KEY=VALUE")]
        filters: Vec<String>,
        #[command(flatten)]
        limits: SourceLimitArgs,
        /// Reuse this key when retrying, so the source is created once
        #[arg(long, value_name = "KEY")]
        idempotency_key: Option<String>,
    },
    /// Get a source: its effective filters, sampling, caps and last sync
    #[command(aliases = ["show", "inspect"])]
    Get {
        /// Source id
        id: String,
    },
    /// Change a source's filters, sampling, caps or schedule (from its next sync)
    #[command(after_help = "Example:
  grad sources update SOURCE_ID --sample-rate 0.5 --max-records-per-day 10000")]
    Update {
        /// Source id
        id: String,
        /// Replace the filters with these KEY=VALUE pairs (repeatable)
        #[arg(
            long = "filter",
            value_name = "KEY=VALUE",
            conflicts_with = "clear_filters"
        )]
        filters: Vec<String>,
        /// Remove every filter
        #[arg(long)]
        clear_filters: bool,
        /// Five-field UTC cron (at most once a minute)
        #[arg(long, value_name = "CRON", conflicts_with = "no_schedule")]
        schedule: Option<String>,
        /// Sync only on request from now on
        #[arg(long)]
        no_schedule: bool,
        #[command(flatten)]
        limits: SourceLimitArgs,
    },
    /// List sources with their status and last error
    #[command(alias = "ls")]
    List {
        /// Only this dataset's sources
        #[arg(long)]
        dataset: Option<String>,
        #[command(flatten)]
        page: PageArgs,
    },
    /// Sync a source now (returns the running sync if one is in progress; resumes a paused source)
    Sync {
        /// Source id
        id: String,
        /// Rescan all available provider history
        #[arg(long)]
        full: bool,
        /// Repair traces starting at this RFC 3339 timestamp (inclusive)
        #[arg(long, requires = "to", conflicts_with_all = ["full", "replay"])]
        from: Option<String>,
        /// Repair traces before this RFC 3339 timestamp (exclusive)
        #[arg(long, requires = "from", conflicts_with_all = ["full", "replay"])]
        to: Option<String>,
        /// Reapply the current mapping to stored provider payloads
        #[arg(long, conflicts_with = "full")]
        replay: bool,
        /// Wait for the returned sync job to finish (later jobs that continue it run on their own)
        #[arg(long)]
        wait: bool,
        /// Give up waiting after this many seconds (the sync keeps running)
        #[arg(long, value_name = "SECS", default_value_t = 3600)]
        timeout: u64,
    },
    /// Disconnect a source (its dataset and versions stay)
    #[command(aliases = ["remove", "rm"])]
    Delete {
        /// Source id
        id: String,
    },
}

/// A source's sampling and record caps (`grad sources create` / `update`).
#[derive(Args, Debug, Clone, Default)]
pub struct SourceLimitArgs {
    /// Sync this share of traces, in (0, 1], chosen by trace id (re-syncs keep the same sample)
    #[arg(long, value_name = "RATE")]
    pub sample_rate: Option<f64>,
    /// At most N new traces per sync (`update`: 0 removes the cap)
    #[arg(long, value_name = "N")]
    pub max_records_per_sync: Option<u64>,
    /// At most N new traces per UTC day (`update`: 0 removes the cap)
    #[arg(long, value_name = "N")]
    pub max_records_per_day: Option<u64>,
    /// Legacy scheduled-worker publish interval in seconds
    #[arg(long, value_name = "SECS")]
    pub version_interval: Option<u64>,
}

#[derive(Subcommand, Debug)]
pub enum LocalCmd {
    /// Start the local server and dashboard on loopback
    #[command(after_help = "\
Examples:
  grad local up                   # foreground, Ctrl-C to stop
  grad local up -d --device cpu   # run in the background
  grad local up -d --port 18790   # use a specific port

Grad automatically provisions its local services on first launch. It saves
the URL and access key in the local profile. Use GRADIATED_PROFILE=local
to target it from another terminal.")]
    Up {
        /// Training device (auto, cpu, mps, cuda[:N], rocm[:N] or xpu[:N])
        #[arg(long)]
        device: Option<String>,
        /// Run in the background (automatic with --json or --no-wait)
        #[arg(long, short = 'd')]
        detach: bool,
        /// Loopback port for the API and dashboard (default 18787)
        #[arg(long)]
        port: Option<u16>,
        /// Return once the process starts, before the API is ready
        #[arg(long)]
        no_wait: bool,
        /// How long to wait for the background server to become ready
        #[arg(long, value_name = "SECS", default_value_t = 180)]
        timeout: u64,
    },
    /// Stop the local server gracefully and keep its data
    Down,
    /// Show the local server URL, readiness and training device
    Status,
    /// Print the background server log
    Logs {
        /// Follow log output until the server stops
        #[arg(long, short = 'f', conflicts_with = "json")]
        follow: bool,
        /// Lines from the end of the log
        #[arg(long, default_value_t = 200)]
        tail: usize,
    },
    /// Stop the server and delete the managed local database and artifacts
    Reset {
        /// Confirm deletion without prompting
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

#[derive(Args, Debug, Clone, Default)]
pub struct PageArgs {
    /// Maximum items
    #[arg(long)]
    pub limit: Option<u32>,
    /// Cursor from a previous page (`next_cursor`)
    #[arg(long)]
    pub cursor: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum EnvsCmd {
    /// Scaffold a Harbor task directory (`task.toml`, `instruction.md`, `environment/`, `solution/`, `tests/`)
    Init(EnvInitArgs),
    /// Turn a Git PR or commit range into a leak-free Harbor task directory
    #[command(name = "from-git")]
    FromGit(EnvFromGitArgs),
    /// Pack and register an environment directory or `.tar.gz` bundle on the server
    Push(EnvPushArgs),
    /// Download and unpack a registered environment bundle into a local directory
    Pull(EnvPullArgs),
    /// List registered environments
    #[command(alias = "ls")]
    List(EnvListArgs),
    /// Inspect a registered environment by id, `name@version`, or `name@latest`
    #[command(aliases = ["show", "inspect"])]
    Get(EnvGetArgs),
    /// Soft-delete a registered environment
    #[command(alias = "rm")]
    Delete(EnvDeleteArgs),
    /// Validate Harbor/sandbox tasks and optionally run local Docker baseline & oracle verification
    Verify(EnvVerifyArgs),
    /// Launch an interactive shell inside a local Docker environment sandbox
    Shell(EnvShellArgs),
    /// Import external benchmark environments
    Import {
        #[command(subcommand)]
        action: EnvImportCmd,
    },
}

#[derive(Args, Debug)]
pub struct EnvInitArgs {
    /// Environment / task name slug (optional when --from is provided)
    pub name: Option<String>,
    /// Auto-detect project layout from an existing repository directory (read-only)
    #[arg(long = "from", value_name = "DIR", conflicts_with = "template")]
    pub from_dir: Option<PathBuf>,
    /// Greenfield template (`minimal`, `python-uv`, or `node-ts`)
    #[arg(long, value_parser = ["minimal", "python-uv", "node-ts"])]
    pub template: Option<String>,
    /// Include a multi-service `environment/docker-compose.yaml` stack
    #[arg(long)]
    pub compose: bool,
    /// Override the inferred Docker base image (e.g. `node:22-slim`, `python:3.12-slim`)
    #[arg(long, value_name = "IMAGE")]
    pub base_image: Option<String>,
    /// Scope `--from` detection and repo copy to a subdirectory inside a monorepo (e.g. `apps/studio`)
    #[arg(long, value_name = "PATH")]
    pub subdir: Option<String>,
    /// Parent directory to scaffold the task in
    #[arg(long, default_value = ".", value_name = "DIR")]
    pub dir: PathBuf,
}

#[derive(Args, Debug)]
pub struct EnvFromGitArgs {
    /// Local Git repository path or remote Git URL (`https://...`, `git@...`, `github:owner/repo`)
    pub source: String,
    /// Base Git ref (commit, tag, or branch) for the unpatched starting state
    #[arg(long, value_name = "REF", conflicts_with = "commit")]
    pub base: Option<String>,
    /// Head Git ref (commit, tag, or branch) containing the solution and tests (default: HEAD)
    #[arg(long, value_name = "REF", conflicts_with = "commit")]
    pub head: Option<String>,
    /// Single commit SHA shortcut (equivalent to `--base <SHA>~1 --head <SHA>`)
    #[arg(long, value_name = "SHA")]
    pub commit: Option<String>,
    /// Environment / task name slug (derived from repo and ref when omitted)
    #[arg(long)]
    pub name: Option<String>,
    /// Parent directory to write the generated Harbor task into
    #[arg(long, default_value = ".", value_name = "DIR")]
    pub dir: PathBuf,
    /// Glob pattern(s) identifying held-back test files (repeatable; auto-detected when omitted)
    #[arg(long = "test-glob", value_name = "GLOB")]
    pub test_globs: Vec<String>,
    /// Explicit test command for `tests/test.sh` (auto-detected from repository stack when omitted)
    #[arg(long, value_name = "CMD")]
    pub test_cmd: Option<String>,
    /// Custom task instruction text or path to a Markdown file
    #[arg(long, value_name = "TEXT_OR_FILE")]
    pub instruction: Option<String>,
    /// Override the inferred Docker base image (e.g. `node:22-slim`, `python:3.12-slim`)
    #[arg(long, value_name = "IMAGE")]
    pub base_image: Option<String>,
    /// Scope archive export, stack detection, and diff patches to a subdirectory inside a monorepo
    #[arg(long, value_name = "PATH")]
    pub subdir: Option<String>,
}

#[derive(Args, Debug, Clone)]
pub struct ProxyArgs {
    /// Loopback bind address
    #[arg(long, default_value = "127.0.0.1", value_name = "HOST")]
    pub host: String,
    /// Bind port (`0` picks an ephemeral free port)
    #[arg(long, default_value_t = 8787, value_name = "PORT")]
    pub port: u16,
    /// Upstream base URL for OpenAI-compatible requests (`/v1/chat/completions`, `/v1/responses`)
    #[arg(long, default_value = "https://api.openai.com", value_name = "URL")]
    pub openai_upstream: String,
    /// Upstream base URL for Anthropic-compatible requests (`/v1/messages`)
    #[arg(long, default_value = "https://api.anthropic.com", value_name = "URL")]
    pub anthropic_upstream: String,
    /// Comma-separated model names or prefixes routed to the configured Gradiated `--base-url`
    #[arg(long, value_delimiter = ',', value_name = "MODELS")]
    pub gradiated_models: Vec<String>,
    /// Inject the contents of this file as the system prompt on outgoing requests
    #[arg(long, value_name = "PATH")]
    pub system_prompt_file: Option<PathBuf>,
    /// Append one `grad.trajectory/1` JSONL record per completed request to this file
    #[arg(long, value_name = "PATH")]
    pub out: Option<PathBuf>,
    /// HTTP header used to identify sessions when not using `/s/<session_id>/...` paths
    #[arg(long, default_value = "x-grad-session", value_name = "HEADER")]
    pub session_header: String,
}

#[derive(Args, Debug)]
pub struct EnvPushArgs {
    /// Path to a Harbor/sandbox directory or `.tar.gz` bundle
    pub path: PathBuf,
    /// Registered environment name slug
    #[arg(long)]
    pub name: String,
    /// Explicit version tag (auto-increments `v1`, `v2`, ... when omitted)
    #[arg(long)]
    pub version: Option<String>,
    /// Optional bundle format hint (`harbor` or `sandbox`)
    #[arg(long, value_parser = ["harbor", "sandbox"])]
    pub format: Option<String>,
}

#[derive(Args, Debug)]
pub struct EnvPullArgs {
    /// Registered environment ref (`env_...`, `name@version`, or `name@latest`)
    #[arg(value_name = "REF")]
    pub reference: String,
    /// Destination directory to unpack the environment bundle into (default: `./<name>`)
    #[arg(long, short = 'o', value_name = "DIR")]
    pub out: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub struct EnvListArgs {
    /// Filter to versions of this exact environment name
    #[arg(long)]
    pub name: Option<String>,
    /// Case-insensitive name substring or exact id filter
    #[arg(long, short = 'q')]
    pub q: Option<String>,
    #[command(flatten)]
    pub page: PageArgs,
}

#[derive(Args, Debug)]
pub struct EnvGetArgs {
    /// Environment id (`env_...`), `name@version`, or `name@latest`
    #[arg(value_name = "REF")]
    pub reference: String,
    /// Include a short-lived presigned bundle download URL
    #[arg(long)]
    pub include_bundle_url: bool,
}

#[derive(Args, Debug)]
pub struct EnvDeleteArgs {
    /// Environment id (`env_...`) or `name@version`
    #[arg(value_name = "ID")]
    pub reference: String,
}

#[derive(Args, Debug)]
pub struct EnvVerifyArgs {
    /// Local Harbor/sandbox directory or registered environment ref (`name@v1`, `env_...`)
    pub path: String,
    /// Execute `solution/solve.sh` and verify `tests/test.sh` passes locally in Docker
    #[arg(long)]
    pub oracle: bool,
    /// Verify `reward == 0` on the unpatched environment before running `solution/solve.sh`
    #[arg(long)]
    pub check_baseline: bool,
    /// Verify only one named task from a multi-task directory
    #[arg(long)]
    pub task: Option<String>,
}

#[derive(Args, Debug)]
pub struct EnvShellArgs {
    /// Local Harbor/sandbox directory or registered environment ref (`name@v1`, `env_...`)
    pub target: String,
    /// Task name inside a multi-task Harbor directory
    #[arg(long)]
    pub task: Option<String>,
    /// Shell executable to start inside the sandbox (default: auto-detect bash or sh)
    #[arg(long, value_name = "BIN")]
    pub shell: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum EnvImportCmd {
    /// Import Harbor tasks from a local path, Git URL, or `github:owner/repo[@ref][:subdir]`
    Harbor(EnvImportHarborArgs),
}

#[derive(Args, Debug)]
pub struct EnvImportHarborArgs {
    /// Local path, Git URL, or `github:owner/repo[@ref][:subdir]`
    pub source: String,
    /// Environment name when pushing to `/v1/environments`
    #[arg(long)]
    pub name: Option<String>,
    /// Push imported environment (local path) or task dataset to the server
    #[arg(long)]
    pub push: bool,
    /// Dataset name (when importing as task records)
    #[arg(long)]
    pub dataset: Option<String>,
    /// Git branch, tag, or commit when importing from a Git repository
    #[arg(long = "ref")]
    pub ref_name: Option<String>,
    /// Subdirectory inside the source containing Harbor tasks
    #[arg(long)]
    pub subdir: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn walk(cmd: &clap::Command, path: &str, missing: &mut Vec<String>) {
        for arg in cmd.get_arguments() {
            if arg.is_hide_set() || matches!(arg.get_id().as_str(), "help" | "version") {
                continue;
            }
            if arg.get_help().is_none() {
                missing.push(format!("{} --{}", path, arg.get_id()));
            }
        }
        for sub in cmd.get_subcommands() {
            if sub.is_hide_set() || sub.get_name() == "help" {
                continue;
            }
            let p = format!("{} {}", path, sub.get_name());
            if sub.get_about().is_none() {
                missing.push(p.clone());
            }
            walk(sub, &p, missing);
        }
    }

    #[test]
    fn every_command_and_flag_has_help() {
        let cmd = Cli::command();
        cmd.clone().debug_assert();
        let mut missing = Vec::new();
        walk(&cmd, "grad", &mut missing);
        assert!(missing.is_empty(), "missing help: {:#?}", missing);
    }

    #[test]
    fn every_root_subcommand_is_in_a_help_group() {
        let cmd = Cli::command();
        let actual: std::collections::BTreeSet<&str> = cmd
            .get_subcommands()
            .filter(|s| s.get_name() != "help")
            .map(|s| s.get_name())
            .collect();
        let mut accounted = std::collections::BTreeSet::new();
        for (_, names) in ROOT_HELP_GROUPS {
            for name in *names {
                assert!(
                    accounted.insert(*name),
                    "duplicate subcommand in ROOT_HELP_GROUPS: {name}"
                );
            }
        }
        for name in HIDDEN_ROOT_COMMANDS {
            assert!(
                accounted.insert(*name),
                "command appears in both ROOT_HELP_GROUPS and HIDDEN_ROOT_COMMANDS: {name}"
            );
            let sub = cmd
                .get_subcommands()
                .find(|s| s.get_name() == *name)
                .unwrap_or_else(|| panic!("unknown hidden command: {name}"));
            assert!(sub.is_hide_set(), "expected {name} to have hide = true");
        }
        assert_eq!(
            actual, accounted,
            "ROOT_HELP_GROUPS + HIDDEN_ROOT_COMMANDS out of sync with Command"
        );
    }

    #[test]
    fn global_debug_redacts_api_key() {
        let g = Global {
            api_key: Some("grad_top_secret_value".into()),
            ..Default::default()
        };
        let dbg = format!("{:?}", g);
        assert!(!dbg.contains("grad_top_secret_value"), "{}", dbg);
        assert!(dbg.contains("REDACTED"), "{}", dbg);
    }
}

#[derive(Subcommand, Debug)]
pub enum DocsCmd {
    /// List article topics and titles
    List,

    /// Read a full article or one section
    Show {
        /// Topic from the article list or search results
        topic: String,
        /// Heading text or heading line number from a search result
        #[arg(long)]
        section: Option<String>,
    },

    /// Search article titles, headings and text
    Search {
        /// Words to find, in any order
        #[arg(required = true)]
        query: Vec<String>,
        /// Maximum results to return
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=100))]
        limit: u32,
    },
}

#[derive(Subcommand, Debug)]
pub enum ToolsCmd {
    /// List available training tools
    List,

    /// Show a tool's input schema, options and matching CLI command
    Describe {
        /// Tool name from `grad tools list`
        name: String,
    },

    /// Call a training tool using a JSON object
    Call {
        /// Tool name from `grad tools list`
        name: String,
        /// Read arguments from a JSON file or from stdin with `-`
        #[arg(long, value_name = "FILE")]
        input: Option<PathBuf>,
        /// Format the response. JSON keeps the full response including page metadata.
        #[arg(long, value_enum, default_value_t = ToolFormat::Json)]
        format: ToolFormat,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum ToolFormat {
    Json,
    Table,
    Csv,
}
