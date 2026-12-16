//! Anonymous CLI usage telemetry.
//!
//! Emits a single `cli_command` event per invocation to Gradiated's public
//! telemetry endpoint (`/api/v1/cli/telemetry`), keyed only by a random local
//! UUIDv4 (`install_id`). Never sends IP addresses, user/account identifiers,
//! file paths, dataset/model names, server URLs, or raw CLI arguments.
//!
//! Opt out via `grad telemetry disable`, `DO_NOT_TRACK=1`, or
//! `GRAD_TELEMETRY_DISABLED=1`. Inspect payloads with `GRAD_TELEMETRY_DEBUG=1`.

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::{ErrorKind, IsTerminal, Write};
use std::path::{Path, PathBuf};
#[cfg(not(windows))]
use std::process::Stdio;
use std::time::Duration;

use crate::cli::{
    ArtifactsCmd, CheckpointsCmd, Command, ConfigCmd, DatasetImportCmd, DatasetsCmd, DocsCmd,
    EnvsCmd, EvalsCmd, Global, ImportsCmd, IntegrationsCmd, KeysCmd, LegacyEvalCmd, LocalCmd,
    ModelsCmd, RunSnapshotsCmd, RunsCmd, SourcesCmd, TelemetryCmd, ToolsCmd,
};
use crate::commands::Ctx;
use crate::output::{
    CliError, CliResult, EXIT_AUTH, EXIT_CONFLICT, EXIT_ERROR, EXIT_ERROR_RATE, EXIT_INTERRUPTED,
    EXIT_NOT_FOUND, EXIT_REGRESSION, EXIT_RUN_FAILED, EXIT_UNAVAILABLE, EXIT_USAGE,
};

pub const DEFAULT_TELEMETRY_URL: &str = "https://api.gradiated.com/api/v1/cli/telemetry";
const DETACHED_HTTP_TIMEOUT: Duration = Duration::from_secs(5);
const NOTICE_LINE: &str = "Note: grad collects anonymous usage telemetry (no IP, prompts, or paths). Run `grad telemetry disable` or set DO_NOT_TRACK=1 to opt out.";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryState {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub install_id: String,
    #[serde(default)]
    pub notice_shown: bool,
    #[serde(default)]
    pub first_event_sent: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisableReason {
    DoNotTrack,
    EnvVar,
    Config,
    CorruptState,
}

impl DisableReason {
    pub fn as_str(self) -> &'static str {
        match self {
            DisableReason::DoNotTrack => "DO_NOT_TRACK",
            DisableReason::EnvVar => "GRAD_TELEMETRY_DISABLED",
            DisableReason::Config => "config",
            DisableReason::CorruptState => "corrupt_state",
        }
    }
}

enum LoadedState {
    Existing(TelemetryState),
    NotFound,
    /// File exists on disk but could not be read or parsed (or had an invalid
    /// install_id while enabled). Never overwrite a potentially opted-out file.
    UnreadableOrCorrupt,
}

#[derive(Debug, Clone, Default)]
pub struct CommandMeta {
    pub command: &'static str,
    pub command_group: &'static str,
    pub skip_telemetry: bool,
    pub target_mode_override: Option<&'static str>,
    pub auth_method: Option<&'static str>,
    pub local_detach: Option<bool>,
    pub format: Option<&'static str>,
    pub provider: Option<&'static str>,
    pub recipe: Option<&'static str>,
    pub wait: Option<bool>,
    pub has_max_cost: Option<bool>,
    pub has_trainfile: Option<bool>,
    pub eval_mode: Option<&'static str>,
}

#[derive(Debug, Serialize)]
struct TelemetryEnvelope {
    install_id: String,
    event_id: String,
    event: &'static str,
    properties: TelemetryProperties,
}

#[derive(Debug, Serialize)]
struct TelemetryProperties {
    command: &'static str,
    command_group: &'static str,
    cli_version: &'static str,
    os: &'static str,
    arch: &'static str,
    install_method: &'static str,
    target_mode: &'static str,
    is_ci: bool,
    is_tty: bool,
    is_first_run: bool,
    output_format: &'static str,
    duration_ms: u64,
    exit_code: u8,
    outcome: &'static str,
    error_kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    auth_method: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_detach: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recipe: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wait: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    has_max_cost: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    has_trainfile: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    eval_mode: Option<&'static str>,
}

/// Active telemetry session prepared before dispatching a command.
pub struct TelemetrySession {
    state_path: PathBuf,
    install_id: String,
    /// When true, this interactive run should print the one-time notice after
    /// the command finishes (so full-screen TUI commands have exited alternate
    /// screen) and persist `notice_shown: true` without sending an event yet.
    show_notice_only: bool,
    create_fresh_state: bool,
    meta: CommandMeta,
    target_mode: &'static str,
    output_format: &'static str,
    is_tty: bool,
    endpoint: String,
    debug: bool,
}

impl TelemetrySession {
    /// Initialize telemetry for this invocation. Returns `None` when disabled,
    /// when the command should not emit telemetry, or when non-interactive and
    /// the first-run notice has not yet been displayed.
    pub fn start(command: &Command, global: &Global, json: bool, plain: bool) -> Option<Self> {
        let meta = extract_command_meta(command, global);
        if meta.skip_telemetry {
            return None;
        }
        if env_disable_reason().is_some() {
            return None;
        }

        let path = state_path()?;
        if is_opted_out_file(&path) {
            return None;
        }
        let stderr_tty = std::io::stderr().is_terminal();
        let can_show_notice = stderr_tty && !json && !plain;

        let (state, show_notice_only, create_fresh_state) = match load_state(&path) {
            LoadedState::UnreadableOrCorrupt => return None,
            LoadedState::NotFound => {
                if !can_show_notice {
                    return None;
                }
                let install_id = generate_uuid_v4()?;
                let fresh = TelemetryState {
                    enabled: true,
                    install_id,
                    notice_shown: true,
                    first_event_sent: false,
                };
                (fresh, true, true)
            }
            LoadedState::Existing(s) => {
                if !s.enabled || !is_valid_uuid(&s.install_id) {
                    return None;
                }
                if !s.notice_shown {
                    if !can_show_notice {
                        return None;
                    }
                    (s, true, false)
                } else {
                    (s, false, false)
                }
            }
        };

        let target_mode = meta
            .target_mode_override
            .unwrap_or_else(|| resolve_target_mode(global));

        Some(Self {
            state_path: path,
            install_id: state.install_id,
            show_notice_only,
            create_fresh_state,
            meta,
            target_mode,
            output_format: if json { "json" } else { "human" },
            is_tty: std::io::stdout().is_terminal() && stderr_tty,
            endpoint: telemetry_url(),
            debug: env_truthy("GRAD_TELEMETRY_DEBUG"),
        })
    }

    /// Record the command outcome and hand off delivery to a detached
    /// `grad __telemetry-send` child process so the CLI exits immediately
    /// without waiting on DNS or network I/O. Never fails or propagates errors.
    pub fn finish(self, duration: Duration, result: &CliResult) {
        if env_disable_reason().is_some() || is_opted_out_file(&self.state_path) {
            return;
        }

        if self.show_notice_only {
            // Print the notice AFTER the command finishes so full-screen TUI
            // commands have restored the normal screen, and persist only after
            // writing the notice succeeds.
            if ensure_private_config_dir(&self.state_path).is_err() {
                return;
            }
            if writeln!(std::io::stderr(), "{NOTICE_LINE}").is_err() {
                return;
            }
            if self.create_fresh_state {
                let fresh = TelemetryState {
                    enabled: true,
                    install_id: self.install_id,
                    notice_shown: true,
                    first_event_sent: false,
                };
                let _ = create_state_exclusive(&self.state_path, &fresh);
            } else {
                let _ = update_state_if_enabled(&self.state_path, |s| s.notice_shown = true);
            }
            return;
        }

        let is_first_run = match load_state(&self.state_path) {
            LoadedState::Existing(s) if s.enabled && is_valid_uuid(&s.install_id) => {
                !s.first_event_sent
            }
            _ => return,
        };
        let Some(event_id) = generate_uuid_v4() else {
            return;
        };
        let (exit_code, outcome, error_kind) = match result {
            Ok(()) => (0u8, "ok", None),
            Err(err) => {
                let code = if (1..=255).contains(&err.exit) {
                    err.exit as u8
                } else {
                    EXIT_ERROR as u8
                };
                let outcome = if err.exit == EXIT_INTERRUPTED {
                    "interrupted"
                } else {
                    "error"
                };
                (code, outcome, Some(classify_error(err)))
            }
        };

        let envelope = TelemetryEnvelope {
            install_id: self.install_id,
            event_id,
            event: "cli_command",
            properties: TelemetryProperties {
                command: self.meta.command,
                command_group: self.meta.command_group,
                cli_version: env!("CARGO_PKG_VERSION"),
                os: current_os(),
                arch: current_arch(),
                install_method: detect_install_method(),
                target_mode: self.target_mode,
                is_ci: detect_ci(),
                is_tty: self.is_tty,
                is_first_run,
                output_format: self.output_format,
                duration_ms: duration.as_millis().min(604_800_000) as u64,
                exit_code,
                outcome,
                error_kind,
                auth_method: self.meta.auth_method,
                local_detach: self.meta.local_detach,
                format: self.meta.format,
                provider: self.meta.provider,
                recipe: self.meta.recipe,
                wait: self.meta.wait,
                has_max_cost: self.meta.has_max_cost,
                has_trainfile: self.meta.has_trainfile,
                eval_mode: self.meta.eval_mode,
            },
        };

        let Ok(body) = serde_json::to_string(&envelope) else {
            return;
        };

        if self.debug {
            let _ = writeln!(std::io::stderr(), "grad telemetry debug: {body}");
        }

        let job = DetachedSendJob {
            endpoint: self.endpoint,
            state_path: self.state_path,
            is_first_run,
            body,
        };
        let Ok(job_json) = serde_json::to_string(&job) else {
            return;
        };
        let Ok(exe) = std::env::current_exe() else {
            return;
        };

        // Spawn a detached child process that delivers the event with a 5s
        // timeout while the parent CLI exits immediately.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let mut cmd = std::process::Command::new(exe);
            cmd.arg("__telemetry-send")
                .env("GRAD_TELEMETRY_JOB_JSON", job_json)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0);
            let _ = cmd.spawn();
        }
        #[cfg(windows)]
        {
            spawn_detached_windows(&exe, &job_json);
        }
        #[cfg(not(any(unix, windows)))]
        {
            let mut cmd = std::process::Command::new(exe);
            cmd.arg("__telemetry-send")
                .env("GRAD_TELEMETRY_JOB_JSON", job_json)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let _ = cmd.spawn();
        }
    }
}

#[cfg(windows)]
fn spawn_detached_windows(exe: &Path, job_json: &str) {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    #[repr(C)]
    struct StartupInfoW {
        cb: u32,
        lp_reserved: *mut u16,
        lp_desktop: *mut u16,
        lp_title: *mut u16,
        dw_x: u32,
        dw_y: u32,
        dw_x_size: u32,
        dw_y_size: u32,
        dw_x_count_chars: u32,
        dw_y_count_chars: u32,
        dw_fill_attribute: u32,
        dw_flags: u32,
        w_show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        h_std_input: *mut c_void,
        h_std_output: *mut c_void,
        h_std_error: *mut c_void,
    }

    #[repr(C)]
    struct ProcessInformation {
        h_process: *mut c_void,
        h_thread: *mut c_void,
        dw_process_id: u32,
        dw_thread_id: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateProcessW(
            lp_application_name: *const u16,
            lp_command_line: *mut u16,
            lp_process_attributes: *mut c_void,
            lp_thread_attributes: *mut c_void,
            b_inherit_handles: i32,
            dw_creation_flags: u32,
            lp_environment: *mut c_void,
            lp_current_directory: *const u16,
            lp_startup_info: *const StartupInfoW,
            lp_process_information: *mut ProcessInformation,
        ) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    let app_wide: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut cmd_wide: Vec<u16> = Vec::new();
    cmd_wide.push(b'"' as u16);
    cmd_wide.extend(exe.as_os_str().encode_wide());
    cmd_wide.extend("\" __telemetry-send\0".encode_utf16());

    // Set the payload env var in the process environment right before exit;
    // `b_inherit_handles = 0` ensures zero handles (including any caller
    // stdout/stderr capture pipes) are inherited by the detached worker.
    std::env::set_var("GRAD_TELEMETRY_JOB_JSON", job_json);

    let mut si: StartupInfoW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<StartupInfoW>() as u32;
    let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };

    // SAFETY: All pointers are valid null-terminated UTF-16 buffers or zeroed
    // Win32 structs for the duration of the call; `b_inherit_handles = 0`.
    let ok = unsafe {
        CreateProcessW(
            app_wide.as_ptr(),
            cmd_wide.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0, // bInheritHandles = FALSE: inherit zero handles
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW,
            std::ptr::null_mut(),
            std::ptr::null(),
            &si,
            &mut pi,
        )
    };
    if ok != 0 {
        unsafe {
            let _ = CloseHandle(pi.h_thread);
            let _ = CloseHandle(pi.h_process);
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct DetachedSendJob {
    endpoint: String,
    state_path: PathBuf,
    is_first_run: bool,
    body: String,
}

/// Close any inherited file descriptors > 2 on Unix before the detached
/// telemetry worker builds its Tokio runtime or opens sockets, so callers
/// holding extra pipes (e.g. FD 3+) do not wait on this worker for EOF.
pub fn close_inherited_fds() {
    #[cfg(unix)]
    {
        extern "C" {
            fn close(fd: i32) -> i32;
        }
        let dir_path = if Path::new("/proc/self/fd").is_dir() {
            "/proc/self/fd"
        } else if Path::new("/dev/fd").is_dir() {
            "/dev/fd"
        } else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(dir_path) else {
            return;
        };
        let fds: Vec<i32> = entries
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok())
            .filter(|&fd| fd > 2)
            .collect();
        for fd in fds {
            // SAFETY: closing inherited FDs > 2 at startup of a dedicated worker
            // process before Tokio or reqwest opens any descriptors.
            unsafe {
                let _ = close(fd);
            }
        }
    }
}

/// Internal entry point for `grad __telemetry-send`. Reads one serialized
/// `DetachedSendJob` from `GRAD_TELEMETRY_JOB_JSON`, delivers the HTTP POST
/// with a 5s timeout, and marks `first_event_sent: true` on success. Never
/// emits output or errors.
pub async fn run_detached_sender() {
    let Ok(raw) = std::env::var("GRAD_TELEMETRY_JOB_JSON") else {
        return;
    };
    let Ok(job) = serde_json::from_str::<DetachedSendJob>(&raw) else {
        return;
    };
    if env_disable_reason().is_some() || is_opted_out_file(&job.state_path) {
        return;
    }
    let Ok(client) = reqwest::Client::builder()
        .timeout(DETACHED_HTTP_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("grad-cli/", env!("CARGO_PKG_VERSION")))
        .build()
    else {
        return;
    };
    if let Ok(resp) = client
        .post(&job.endpoint)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(job.body)
        .send()
        .await
    {
        if resp.status().is_success() && job.is_first_run {
            let _ = update_state_if_enabled(&job.state_path, |s| {
                s.first_event_sent = true;
            });
        }
    }
}

/// Handle `grad telemetry status|enable|disable`.
pub fn run_command(ctx: &Ctx, action: TelemetryCmd) -> CliResult {
    let path = state_path().ok_or_else(|| {
        CliError::usage("cannot find a config directory: set HOME or XDG_CONFIG_HOME")
    })?;

    match action {
        TelemetryCmd::Status => {
            let opted_out_sentinel = is_opted_out_file(&path);
            let loaded = load_state(&path);
            let (config_enabled, install_id, corrupt) = match loaded {
                LoadedState::Existing(s) => (
                    s.enabled && !opted_out_sentinel,
                    is_valid_uuid(&s.install_id).then_some(s.install_id),
                    false,
                ),
                LoadedState::NotFound => (!opted_out_sentinel, None, false),
                LoadedState::UnreadableOrCorrupt => (false, None, !opted_out_sentinel),
            };
            let env_reason = env_disable_reason();
            let effective_enabled = config_enabled && env_reason.is_none();
            let reason = env_reason.or(if corrupt {
                Some(DisableReason::CorruptState)
            } else if !config_enabled {
                Some(DisableReason::Config)
            } else {
                None
            });
            let endpoint = telemetry_url();
            if ctx.out.json {
                return ctx.out.done(&json!({
                    "enabled": effective_enabled,
                    "config_enabled": config_enabled,
                    "disabled_by": reason.map(DisableReason::as_str),
                    "install_id": install_id,
                    "endpoint": endpoint,
                    "state_path": path.to_string_lossy(),
                }));
            }
            let status_label = if effective_enabled {
                "enabled"
            } else {
                "disabled"
            };
            ctx.out.kv(&[
                ("telemetry", status_label.to_string()),
                (
                    "disabled_by",
                    reason
                        .map(|r| r.as_str().to_string())
                        .unwrap_or_else(|| "-".to_string()),
                ),
                ("install_id", install_id.unwrap_or_else(|| "-".to_string())),
                ("endpoint", endpoint),
                ("state_path", path.display().to_string()),
            ]);
            Ok(())
        }
        TelemetryCmd::Enable => {
            let mut state = match load_state(&path) {
                LoadedState::Existing(mut s) => {
                    if !is_valid_uuid(&s.install_id) {
                        s.install_id = generate_uuid_v4().ok_or_else(|| {
                            CliError::general(
                                "rng_error",
                                "failed to generate anonymous install ID",
                            )
                        })?;
                    }
                    s
                }
                LoadedState::NotFound | LoadedState::UnreadableOrCorrupt => TelemetryState {
                    enabled: true,
                    install_id: generate_uuid_v4().ok_or_else(|| {
                        CliError::general("rng_error", "failed to generate anonymous install ID")
                    })?,
                    notice_shown: true,
                    first_event_sent: false,
                },
            };
            state.enabled = true;
            state.notice_shown = true;
            save_state_atomic(&path, &state).map_err(|e| {
                CliError::general("io_error", format!("failed to save telemetry state: {e}"))
            })?;
            remove_opted_out_file(&path).map_err(|e| {
                CliError::general("io_error", format!("failed to clear opt-out sentinel: {e}"))
            })?;
            let env_reason = env_disable_reason();
            if ctx.out.json {
                return ctx.out.done(&json!({
                    "enabled": env_reason.is_none(),
                    "config_enabled": true,
                    "disabled_by": env_reason.map(DisableReason::as_str),
                    "install_id": state.install_id,
                    "state_path": path.to_string_lossy(),
                }));
            }
            if let Some(reason) = env_reason {
                ctx.out.line(format!(
                    "Anonymous telemetry enabled in config (currently overridden by {}).",
                    reason.as_str()
                ));
            } else {
                ctx.out.line("Anonymous telemetry enabled.");
            }
            Ok(())
        }
        TelemetryCmd::Disable => {
            // Write the dedicated opt-out sentinel first. Automatic state
            // updates never touch this file, so concurrent CLI commands can
            // never undo an explicit opt-out.
            write_opted_out_file(&path).map_err(|e| {
                CliError::general("io_error", format!("failed to save telemetry opt-out: {e}"))
            })?;
            let install_id = match load_state(&path) {
                LoadedState::Existing(mut s) => {
                    s.enabled = false;
                    s.notice_shown = true;
                    let _ = save_state_atomic(&path, &s);
                    is_valid_uuid(&s.install_id).then_some(s.install_id)
                }
                LoadedState::NotFound | LoadedState::UnreadableOrCorrupt => None,
            };
            if ctx.out.json {
                return ctx.out.done(&json!({
                    "enabled": false,
                    "config_enabled": false,
                    "disabled_by": "config",
                    "install_id": install_id,
                    "state_path": path.to_string_lossy(),
                }));
            }
            ctx.out.line("Anonymous telemetry disabled.");
            Ok(())
        }
    }
}

pub fn state_path() -> Option<PathBuf> {
    let cfg = grad_sdk::ConfigFile::default_path()?;
    Some(cfg.parent()?.join("telemetry.json"))
}

fn opt_out_sentinel_path(state_path: &Path) -> Option<PathBuf> {
    Some(state_path.parent()?.join("telemetry.disabled"))
}

fn is_opted_out_file(state_path: &Path) -> bool {
    opt_out_sentinel_path(state_path).is_some_and(|p| p.exists())
}

fn ensure_private_config_dir(file_path: &Path) -> std::io::Result<()> {
    let parent = file_path.parent().ok_or_else(|| {
        std::io::Error::new(ErrorKind::InvalidInput, "telemetry path has no parent")
    })?;
    let existed = parent.exists();
    std::fs::create_dir_all(parent)?;
    #[cfg(unix)]
    if !existed {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = existed;
    Ok(())
}

fn tighten_file_mode(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn write_opted_out_file(state_path: &Path) -> std::io::Result<()> {
    let sentinel = opt_out_sentinel_path(state_path).ok_or_else(|| {
        std::io::Error::new(ErrorKind::InvalidInput, "telemetry path has no parent")
    })?;
    ensure_private_config_dir(&sentinel)?;
    std::fs::write(&sentinel, b"disabled\n")?;
    tighten_file_mode(&sentinel);
    Ok(())
}

fn remove_opted_out_file(state_path: &Path) -> std::io::Result<()> {
    if let Some(sentinel) = opt_out_sentinel_path(state_path) {
        match std::fs::remove_file(&sentinel) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

fn load_state(path: &Path) -> LoadedState {
    match std::fs::read_to_string(path) {
        Ok(raw) => match serde_json::from_str::<TelemetryState>(&raw) {
            Ok(parsed) => {
                // Respect explicit opt-out even if install_id is missing/empty.
                if !parsed.enabled || is_valid_uuid(&parsed.install_id) {
                    LoadedState::Existing(parsed)
                } else {
                    LoadedState::UnreadableOrCorrupt
                }
            }
            Err(_) => LoadedState::UnreadableOrCorrupt,
        },
        Err(err) if err.kind() == ErrorKind::NotFound => LoadedState::NotFound,
        Err(_) => LoadedState::UnreadableOrCorrupt,
    }
}

fn create_state_exclusive(path: &Path, state: &TelemetryState) -> std::io::Result<()> {
    ensure_private_config_dir(path)?;
    let body = serde_json::to_string_pretty(state).map_err(std::io::Error::other)?;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    f.write_all(body.as_bytes())?;
    f.write_all(b"\n")?;
    f.sync_all()?;
    tighten_file_mode(path);
    Ok(())
}

/// Re-read the current state file and apply `mutate` only if the file is still
/// valid and `enabled == true`. Prevents overwriting a concurrent `grad telemetry disable`.
fn update_state_if_enabled(path: &Path, mutate: impl FnOnce(&mut TelemetryState)) -> bool {
    let LoadedState::Existing(mut current) = load_state(path) else {
        return false;
    };
    if !current.enabled || !is_valid_uuid(&current.install_id) {
        return false;
    }
    mutate(&mut current);
    save_state_atomic(path, &current).is_ok()
}

fn save_state_atomic(path: &Path, state: &TelemetryState) -> std::io::Result<()> {
    ensure_private_config_dir(path)?;
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(ErrorKind::InvalidInput, "telemetry path has no parent")
    })?;
    let body = serde_json::to_string_pretty(state).map_err(std::io::Error::other)?;
    let suffix = generate_uuid_v4().unwrap_or_else(|| format!("{}", std::process::id()));
    let tmp = parent.join(format!(".telemetry.{suffix}.tmp"));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(body.as_bytes())?;
        f.write_all(b"\n")?;
        f.sync_all()?;
        tighten_file_mode(&tmp);
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn telemetry_url() -> String {
    std::env::var("GRAD_TELEMETRY_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_TELEMETRY_URL.to_string())
}

fn env_disable_reason() -> Option<DisableReason> {
    if env_truthy("DO_NOT_TRACK") {
        return Some(DisableReason::DoNotTrack);
    }
    if env_truthy("GRAD_TELEMETRY_DISABLED") {
        return Some(DisableReason::EnvVar);
    }
    None
}

fn env_truthy(name: &str) -> bool {
    std::env::var(name).ok().is_some_and(|v| {
        let trimmed = v.trim();
        !trimmed.is_empty()
            && !matches!(
                trimmed.to_ascii_lowercase().as_str(),
                "0" | "false" | "f" | "no" | "n" | "off"
            )
    })
}

fn detect_ci() -> bool {
    const CI_VARS: &[&str] = &[
        "CI",
        "GITHUB_ACTIONS",
        "GITLAB_CI",
        "CIRCLECI",
        "BUILDKITE",
        "JENKINS_URL",
        "TF_BUILD",
    ];
    CI_VARS.iter().any(|k| env_truthy(k))
}

fn current_os() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macos",
        "linux" => "linux",
        "windows" => "windows",
        _ => "other",
    }
}

fn current_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "aarch64",
        "x86_64" => "x86_64",
        _ => "other",
    }
}

fn detect_install_method() -> &'static str {
    let Ok(exe) = std::env::current_exe() else {
        return "unknown";
    };
    let lower = exe.to_string_lossy().to_ascii_lowercase();
    if lower.contains("/cellar/") || lower.contains("/homebrew/") || lower.contains("/linuxbrew/") {
        "homebrew"
    } else if lower.contains("/.cargo/bin/") || lower.contains("\\.cargo\\bin\\") {
        "cargo"
    } else {
        "binary"
    }
}

fn resolve_target_mode(global: &Global) -> &'static str {
    let resolved = match grad_sdk::config::resolve(&grad_sdk::config::ConfigInputs {
        base_url: global.base_url.clone(),
        profile: global.profile.clone(),
        ..Default::default()
    }) {
        Ok(r) => r,
        Err(_) => return "none",
    };
    classify_target_url(&resolved.base_url)
}

fn classify_target_url(url: &str) -> &'static str {
    if grad_sdk::config::is_loopback(url) {
        return "local";
    }
    if let Ok(parsed) = url::Url::parse(url) {
        if let Some(host) = parsed.host_str() {
            let h = host.to_ascii_lowercase();
            if h == "gradiated.com" || h.ends_with(".gradiated.com") {
                return "cloud";
            }
        }
    }
    "self_hosted"
}

fn classify_error(err: &CliError) -> &'static str {
    if err.code == "connection_error" || err.code == "timeout" {
        return "network";
    }
    match err.exit {
        EXIT_USAGE => "usage",
        EXIT_AUTH => "auth",
        EXIT_NOT_FOUND => "not_found",
        EXIT_CONFLICT => "conflict",
        EXIT_UNAVAILABLE => "unavailable",
        EXIT_RUN_FAILED => "run_failed",
        EXIT_REGRESSION => "regression",
        EXIT_ERROR_RATE => "error_rate",
        EXIT_INTERRUPTED => "interrupted",
        _ => "other",
    }
}

fn generate_uuid_v4() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).ok()?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Some(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3],
        bytes[4], bytes[5],
        bytes[6], bytes[7],
        bytes[8], bytes[9],
        bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    ))
}

fn is_valid_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 36 {
        return false;
    }
    for (i, &c) in b.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if c != b'-' {
                return false;
            }
        } else if !c.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn normalize_recipe(recipe: Option<&str>) -> Option<&'static str> {
    let r = recipe?.trim().to_ascii_lowercase();
    if r.is_empty() {
        return None;
    }
    Some(match r.as_str() {
        "router" => "router",
        "sft" => "sft",
        "dpo" => "dpo",
        "rl" => "rl",
        "grpo" => "grpo",
        "embedding" => "embedding",
        "classifier" => "classifier",
        "decision-model" | "decision_model" | "decision" => "decision-model",
        "cartridge" => "cartridge",
        "distill" => "distill",
        "reward-model" | "reward_model" | "reward" => "reward-model",
        _ => "other",
    })
}

fn normalize_provider(provider: Option<&str>) -> Option<&'static str> {
    let p = provider?.trim().to_ascii_lowercase();
    if p.is_empty() {
        return None;
    }
    Some(match p.as_str() {
        "langfuse" => "langfuse",
        "langsmith" => "langsmith",
        "braintrust" => "braintrust",
        "posthog" => "posthog",
        "phoenix" => "phoenix",
        "gradiated" => "gradiated",
        "huggingface" | "hf" => "huggingface",
        "wandb" => "wandb",
        "mlflow" => "mlflow",
        _ => "other",
    })
}

fn normalize_format(format: Option<&str>) -> Option<&'static str> {
    let f = format?.trim().to_ascii_lowercase();
    if f.is_empty() {
        return None;
    }
    Some(match f.as_str() {
        "auto" => "auto",
        "jsonl" => "jsonl",
        "json" => "json",
        "parquet" => "parquet",
        "otel" => "otel",
        "langfuse" => "langfuse",
        "posthog" => "posthog",
        "braintrust" => "braintrust",
        "langsmith" => "langsmith",
        "phoenix" => "phoenix",
        "gradiated" => "gradiated",
        "openai_chat" => "openai_chat",
        "grad_trajectories" => "grad_trajectories",
        "files" => "files",
        "tar" => "tar",
        "url" => "url",
        _ => "other",
    })
}

pub fn extract_command_meta(cmd: &Command, global: &Global) -> CommandMeta {
    match cmd {
        Command::Docs { action, .. } => CommandMeta {
            command: match action {
                Some(DocsCmd::List) | None => "docs list",
                Some(DocsCmd::Search { .. }) => "docs search",
                Some(DocsCmd::Show { .. }) => "docs show",
            },
            command_group: "docs",
            skip_telemetry: true,
            target_mode_override: Some("none"),
            ..Default::default()
        },
        Command::Tools { action } => CommandMeta {
            command: match action {
                ToolsCmd::List => "tools list",
                ToolsCmd::Describe { .. } => "tools describe",
                ToolsCmd::Call { .. } => "tools call",
            },
            command_group: "tools",
            ..Default::default()
        },
        Command::Login(a) => CommandMeta {
            command: "login",
            command_group: "auth",
            auth_method: Some(if a.api_key_stdin || global.api_key.is_some() {
                "api_key"
            } else if a.device || a.no_browser {
                "device"
            } else {
                "browser"
            }),
            ..Default::default()
        },
        Command::Logout => CommandMeta {
            command: "logout",
            command_group: "auth",
            ..Default::default()
        },
        Command::Whoami => CommandMeta {
            command: "whoami",
            command_group: "auth",
            ..Default::default()
        },
        Command::Config { action } => CommandMeta {
            command: match action {
                ConfigCmd::Show => "config show",
                ConfigCmd::Path => "config path",
            },
            command_group: "auth",
            target_mode_override: Some("none"),
            ..Default::default()
        },
        Command::Models { action } => CommandMeta {
            command: match action {
                ModelsCmd::List { .. } => "models list",
                ModelsCmd::Get { .. } => "models get",
            },
            command_group: "train",
            recipe: match action {
                ModelsCmd::List { recipe } => normalize_recipe(recipe.as_deref()),
                ModelsCmd::Get { .. } => None,
            },
            ..Default::default()
        },
        Command::Datasets { action } => match action {
            DatasetsCmd::List { .. } => CommandMeta {
                command: "datasets list",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::Inspect { .. } => CommandMeta {
                command: "datasets inspect",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::Validate { recipe, .. } => CommandMeta {
                command: "datasets validate",
                command_group: "data",
                recipe: normalize_recipe(recipe.as_deref()),
                ..Default::default()
            },
            DatasetsCmd::Preview { recipe, .. } => CommandMeta {
                command: "datasets preview",
                command_group: "data",
                recipe: normalize_recipe(Some(recipe)),
                ..Default::default()
            },
            DatasetsCmd::Readiness { .. } => CommandMeta {
                command: "datasets readiness",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::Get { .. } => CommandMeta {
                command: "datasets get",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::Versions { .. } => CommandMeta {
                command: "datasets versions",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::View { .. } => CommandMeta {
                command: "datasets view",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::Create { .. } => CommandMeta {
                command: "datasets create",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::Delete { .. } => CommandMeta {
                command: "datasets delete",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::Push { .. } => CommandMeta {
                command: "datasets push",
                command_group: "data",
                format: Some("jsonl"),
                ..Default::default()
            },
            DatasetsCmd::Records { .. } => CommandMeta {
                command: "datasets records",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::Record { .. } => CommandMeta {
                command: "datasets record",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::Render { .. } => CommandMeta {
                command: "datasets render",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::Score { .. } => CommandMeta {
                command: "datasets score",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::Filter { .. } => CommandMeta {
                command: "datasets filter",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::Import { source } => match source {
                DatasetImportCmd::File(a) => CommandMeta {
                    command: "datasets import file",
                    command_group: "data",
                    format: normalize_format(a.connector.as_deref().or(a.format.as_deref()))
                        .or(Some("auto")),
                    wait: Some(!a.wait.no_wait),
                    ..Default::default()
                },
                DatasetImportCmd::Hf { wait, .. } => CommandMeta {
                    command: "datasets import hf",
                    command_group: "data",
                    provider: Some("huggingface"),
                    wait: Some(!wait.no_wait),
                    ..Default::default()
                },
                DatasetImportCmd::Benchmark { wait, .. } => CommandMeta {
                    command: "datasets import benchmark",
                    command_group: "data",
                    wait: Some(!wait.no_wait),
                    ..Default::default()
                },
            },
            DatasetsCmd::Imports { .. } => CommandMeta {
                command: "datasets imports",
                command_group: "data",
                ..Default::default()
            },
            DatasetsCmd::Download { .. } => CommandMeta {
                command: "datasets download",
                command_group: "data",
                ..Default::default()
            },
        },
        Command::Envs { action } => CommandMeta {
            command: match action {
                EnvsCmd::Init { .. } => "envs init",
                EnvsCmd::FromGit { .. } => "envs from-git",
                EnvsCmd::List { .. } => "envs list",
                EnvsCmd::Get { .. } => "envs get",
                EnvsCmd::Push { .. } => "envs push",
                EnvsCmd::Pull { .. } => "envs pull",
                EnvsCmd::Verify { .. } => "envs verify",
                EnvsCmd::Shell { .. } => "envs shell",
                EnvsCmd::Delete { .. } => "envs delete",
                EnvsCmd::Import { .. } => "envs import",
            },
            command_group: "envs",
            ..Default::default()
        },
        Command::Import(a) => CommandMeta {
            command: "import",
            command_group: "data",
            format: normalize_format(a.connector.as_deref().or(a.format.as_deref()))
                .or(Some("auto")),
            wait: Some(!a.wait.no_wait),
            ..Default::default()
        },
        Command::Imports { action } => CommandMeta {
            command: match action {
                ImportsCmd::List { .. } => "imports list",
                ImportsCmd::Get { .. } => "imports get",
                ImportsCmd::Wait { .. } => "imports wait",
            },
            command_group: "data",
            ..Default::default()
        },
        Command::Render(_) => CommandMeta {
            command: "render",
            command_group: "data",
            ..Default::default()
        },
        Command::Serve { .. } => CommandMeta {
            command: "serve",
            command_group: "train",
            ..Default::default()
        },
        Command::Train(a) => CommandMeta {
            command: if a.plan { "train plan" } else { "train" },
            command_group: "train",
            recipe: normalize_recipe(a.spec.recipe.as_deref()),
            wait: Some(a.wait),
            has_max_cost: Some(a.spec.max_cost_usd.is_some()),
            has_trainfile: Some(a.spec.file.is_some()),
            ..Default::default()
        },
        Command::Runs { action } => match action {
            RunsCmd::Plan(spec) => CommandMeta {
                command: "runs plan",
                command_group: "train",
                recipe: normalize_recipe(spec.recipe.as_deref()),
                has_max_cost: Some(spec.max_cost_usd.is_some()),
                has_trainfile: Some(spec.file.is_some()),
                ..Default::default()
            },
            RunsCmd::Create(a) => CommandMeta {
                command: if a.plan { "runs plan" } else { "runs create" },
                command_group: "train",
                recipe: normalize_recipe(a.spec.recipe.as_deref()),
                wait: Some(a.wait),
                has_max_cost: Some(a.spec.max_cost_usd.is_some()),
                has_trainfile: Some(a.spec.file.is_some()),
                ..Default::default()
            },
            RunsCmd::List { .. } => CommandMeta {
                command: "runs list",
                command_group: "train",
                ..Default::default()
            },
            RunsCmd::Counts { .. } => CommandMeta {
                command: "runs counts",
                command_group: "train",
                ..Default::default()
            },
            RunsCmd::Get { .. } => CommandMeta {
                command: "runs get",
                command_group: "train",
                ..Default::default()
            },
            RunsCmd::Watch { .. } => CommandMeta {
                command: "runs watch",
                command_group: "train",
                ..Default::default()
            },
            RunsCmd::View { .. } => CommandMeta {
                command: "runs view",
                command_group: "train",
                ..Default::default()
            },
            RunsCmd::Deployments { .. } => CommandMeta {
                command: "runs deployments",
                command_group: "train",
                ..Default::default()
            },
            RunsCmd::Metrics { .. } => CommandMeta {
                command: "runs metrics",
                command_group: "train",
                ..Default::default()
            },
            RunsCmd::Events { .. } => CommandMeta {
                command: "runs events",
                command_group: "train",
                ..Default::default()
            },
            RunsCmd::Examples { .. } => CommandMeta {
                command: "runs examples",
                command_group: "train",
                ..Default::default()
            },
            RunsCmd::Checkpoints { .. } => CommandMeta {
                command: "runs checkpoints",
                command_group: "train",
                ..Default::default()
            },
            RunsCmd::Snapshots { action } => CommandMeta {
                command: match action {
                    RunSnapshotsCmd::List { .. } => "runs snapshots list",
                    RunSnapshotsCmd::Release { .. } => "runs snapshots release",
                },
                command_group: "train",
                ..Default::default()
            },
            RunsCmd::Cancel { .. } => CommandMeta {
                command: "runs cancel",
                command_group: "train",
                ..Default::default()
            },
            RunsCmd::Resume { wait, .. } => CommandMeta {
                command: "runs resume",
                command_group: "train",
                wait: Some(*wait),
                ..Default::default()
            },
            RunsCmd::Promote { .. } => CommandMeta {
                command: "runs promote",
                command_group: "train",
                ..Default::default()
            },
            RunsCmd::Wait { .. } => CommandMeta {
                command: "runs wait",
                command_group: "train",
                wait: Some(true),
                ..Default::default()
            },
        },
        Command::Eval(top) => match &top.action {
            Some(LegacyEvalCmd::Plan(_)) => CommandMeta {
                command: "eval plan",
                command_group: "eval",
                eval_mode: Some("dataset"),
                ..Default::default()
            },
            Some(LegacyEvalCmd::Create(a)) => CommandMeta {
                command: "eval create",
                command_group: "eval",
                wait: Some(a.wait),
                eval_mode: Some(if a.env.is_some() { "env" } else { "dataset" }),
                ..Default::default()
            },
            Some(LegacyEvalCmd::List { .. }) => CommandMeta {
                command: "eval list",
                command_group: "eval",
                ..Default::default()
            },
            Some(LegacyEvalCmd::Get { .. }) => CommandMeta {
                command: "eval get",
                command_group: "eval",
                ..Default::default()
            },
            Some(LegacyEvalCmd::View { .. }) => CommandMeta {
                command: "eval view",
                command_group: "eval",
                ..Default::default()
            },
            Some(LegacyEvalCmd::Wait { .. }) => CommandMeta {
                command: "eval wait",
                command_group: "eval",
                wait: Some(true),
                ..Default::default()
            },
            Some(LegacyEvalCmd::Cancel { .. }) => CommandMeta {
                command: "eval cancel",
                command_group: "eval",
                ..Default::default()
            },
            Some(LegacyEvalCmd::Results { .. }) => CommandMeta {
                command: "eval results",
                command_group: "eval",
                ..Default::default()
            },
            Some(LegacyEvalCmd::Outputs { .. }) => CommandMeta {
                command: "eval outputs",
                command_group: "eval",
                ..Default::default()
            },
            Some(LegacyEvalCmd::Failures { .. }) => CommandMeta {
                command: "eval failures",
                command_group: "eval",
                ..Default::default()
            },
            None => CommandMeta {
                command: if top.run.plan { "eval plan" } else { "eval" },
                command_group: "eval",
                wait: Some(top.run.wait),
                eval_mode: Some(if top.run.env.is_some() {
                    "env"
                } else {
                    "dataset"
                }),
                ..Default::default()
            },
        },
        Command::Evals { action } => CommandMeta {
            command: match action {
                EvalsCmd::Plan(_) => "evals plan",
                EvalsCmd::Create(_) => "evals create",
                EvalsCmd::List { .. } => "evals list",
                EvalsCmd::Get { .. } => "evals get",
                EvalsCmd::View { .. } => "evals view",
                EvalsCmd::Wait { .. } => "evals wait",
                EvalsCmd::Cancel { .. } => "evals cancel",
                EvalsCmd::Results { .. } => "evals results",
                EvalsCmd::Outputs { .. } => "evals outputs",
                EvalsCmd::Failures { .. } => "evals failures",
            },
            command_group: "eval",
            wait: match action {
                EvalsCmd::Create(a) => Some(a.wait),
                EvalsCmd::Wait { .. } => Some(true),
                _ => None,
            },
            eval_mode: match action {
                EvalsCmd::Plan(_) => Some("dataset"),
                EvalsCmd::Create(a) => Some(if a.env.is_some() { "env" } else { "dataset" }),
                _ => None,
            },
            ..Default::default()
        },
        Command::Artifacts { action } => match action {
            ArtifactsCmd::List { .. } => CommandMeta {
                command: "artifacts list",
                command_group: "artifacts",
                ..Default::default()
            },
            ArtifactsCmd::Export { .. } => CommandMeta {
                command: "artifacts export",
                command_group: "artifacts",
                ..Default::default()
            },
            ArtifactsCmd::Get { .. } => CommandMeta {
                command: "artifacts get",
                command_group: "artifacts",
                ..Default::default()
            },
            ArtifactsCmd::View { .. } => CommandMeta {
                command: "artifacts view",
                command_group: "artifacts",
                ..Default::default()
            },
            ArtifactsCmd::Download {
                url,
                archive,
                output,
                ..
            } => CommandMeta {
                command: "artifacts download",
                command_group: "artifacts",
                format: Some(if *url {
                    "url"
                } else if archive.is_some() && output.is_none() {
                    "tar"
                } else {
                    "files"
                }),
                ..Default::default()
            },
            ArtifactsCmd::Upload { import, .. } => CommandMeta {
                command: "artifacts upload",
                command_group: "artifacts",
                wait: Some(!import.wait.no_wait),
                ..Default::default()
            },
            ArtifactsCmd::Import { import, .. } => CommandMeta {
                command: "artifacts import",
                command_group: "artifacts",
                provider: Some("huggingface"),
                wait: Some(!import.wait.no_wait),
                ..Default::default()
            },
            ArtifactsCmd::ListImports { .. } => CommandMeta {
                command: "artifacts list-imports",
                command_group: "artifacts",
                ..Default::default()
            },
            ArtifactsCmd::GetImport { .. } => CommandMeta {
                command: "artifacts get-import",
                command_group: "artifacts",
                ..Default::default()
            },
            ArtifactsCmd::WaitImport { .. } => CommandMeta {
                command: "artifacts wait-import",
                command_group: "artifacts",
                wait: Some(true),
                ..Default::default()
            },
        },
        Command::Deploy(a) => CommandMeta {
            command: "deploy",
            command_group: "deploy",
            wait: Some(!a.no_wait),
            ..Default::default()
        },
        Command::Check(_) => CommandMeta {
            command: "check",
            command_group: "deploy",
            ..Default::default()
        },
        Command::Checkpoints { action } => CommandMeta {
            command: match action {
                CheckpointsCmd::Get { .. } => "checkpoints get",
                CheckpointsCmd::View { .. } => "checkpoints view",
                CheckpointsCmd::Update { .. } => "checkpoints update",
                CheckpointsCmd::Promote { .. } => "checkpoints promote",
            },
            command_group: "train",
            ..Default::default()
        },
        Command::Keys { action } => CommandMeta {
            command: match action {
                KeysCmd::List { .. } => "keys list",
                KeysCmd::Get { .. } => "keys get",
                KeysCmd::Create { .. } => "keys create",
                KeysCmd::Revoke { .. } => "keys revoke",
            },
            command_group: "auth",
            ..Default::default()
        },
        Command::Usage(_) => CommandMeta {
            command: "usage",
            command_group: "auth",
            ..Default::default()
        },
        Command::Integrations { action } => CommandMeta {
            command: match action {
                IntegrationsCmd::Add { .. } => "integrations add",
                IntegrationsCmd::List { .. } => "integrations list",
                IntegrationsCmd::Get { .. } => "integrations get",
                IntegrationsCmd::Test { .. } => "integrations test",
                IntegrationsCmd::Update { .. } => "integrations update",
                IntegrationsCmd::Rm { .. } => "integrations rm",
            },
            command_group: "integrations",
            provider: match action {
                IntegrationsCmd::Add { provider, .. } => normalize_provider(Some(provider)),
                IntegrationsCmd::List { provider, .. } => normalize_provider(provider.as_deref()),
                _ => None,
            },
            ..Default::default()
        },
        Command::Sources { action } => CommandMeta {
            command: match action {
                SourcesCmd::Add { .. } => "sources add",
                SourcesCmd::Get { .. } => "sources get",
                SourcesCmd::Update { .. } => "sources update",
                SourcesCmd::List { .. } => "sources list",
                SourcesCmd::Sync { .. } => "sources sync",
                SourcesCmd::Delete { .. } => "sources delete",
            },
            command_group: "sources",
            provider: match action {
                SourcesCmd::Add { provider, .. } => normalize_provider(provider.as_deref()),
                _ => None,
            },
            wait: match action {
                SourcesCmd::Sync { wait, .. } => Some(*wait),
                _ => None,
            },
            ..Default::default()
        },
        Command::Ui(_) => CommandMeta {
            command: "ui",
            command_group: "ui",
            ..Default::default()
        },
        Command::Doctor => CommandMeta {
            command: "doctor",
            command_group: "local",
            ..Default::default()
        },
        Command::Completion { .. } => CommandMeta {
            command: "completion",
            command_group: "other",
            skip_telemetry: true,
            target_mode_override: Some("none"),
            ..Default::default()
        },
        Command::Local { action: None, .. } => CommandMeta {
            command: "local up",
            command_group: "local",
            target_mode_override: Some("local"),
            ..Default::default()
        },
        Command::Local {
            action: Some(action),
            ..
        } => match action {
            LocalCmd::Up {
                detach, no_wait, ..
            } => CommandMeta {
                command: "local up",
                command_group: "local",
                target_mode_override: Some("local"),
                local_detach: Some(*detach || *no_wait),
                ..Default::default()
            },
            LocalCmd::Down => CommandMeta {
                command: "local down",
                command_group: "local",
                target_mode_override: Some("local"),
                ..Default::default()
            },
            LocalCmd::Status => CommandMeta {
                command: "local status",
                command_group: "local",
                target_mode_override: Some("local"),
                ..Default::default()
            },
            LocalCmd::Logs { .. } => CommandMeta {
                command: "local logs",
                command_group: "local",
                target_mode_override: Some("local"),
                ..Default::default()
            },
            LocalCmd::Reset { .. } => CommandMeta {
                command: "local reset",
                command_group: "local",
                target_mode_override: Some("local"),
                ..Default::default()
            },
        },
        Command::Proxy(_) => CommandMeta {
            command: "proxy",
            command_group: "proxy",
            ..Default::default()
        },
        Command::Telemetry { action } => CommandMeta {
            command: match action {
                TelemetryCmd::Status => "telemetry status",
                TelemetryCmd::Enable => "telemetry enable",
                TelemetryCmd::Disable => "telemetry disable",
            },
            command_group: "telemetry",
            skip_telemetry: matches!(action, TelemetryCmd::Disable | TelemetryCmd::Enable),
            target_mode_override: Some("none"),
            ..Default::default()
        },
        Command::InternalTelemetrySend => CommandMeta {
            command: "other",
            command_group: "telemetry",
            skip_telemetry: true,
            target_mode_override: Some("none"),
            ..Default::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_v4_format_is_valid() {
        let u1 = generate_uuid_v4().expect("uuid");
        let u2 = generate_uuid_v4().expect("uuid");
        assert!(is_valid_uuid(&u1), "invalid uuid: {u1}");
        assert!(is_valid_uuid(&u2), "invalid uuid: {u2}");
        assert_ne!(u1, u2);
        assert_eq!(u1.as_bytes()[14], b'4');
        assert!(matches!(u1.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    }

    #[test]
    fn classify_target_urls() {
        assert_eq!(classify_target_url("https://api.gradiated.com"), "cloud");
        assert_eq!(
            classify_target_url("https://staging.gradiated.com"),
            "cloud"
        );
        assert_eq!(classify_target_url("http://127.0.0.1:18787"), "local");
        assert_eq!(classify_target_url("http://localhost:8080"), "local");
        assert_eq!(
            classify_target_url("https://grad.example.com"),
            "self_hosted"
        );
    }

    #[test]
    fn normalize_enums_never_echo_arbitrary_text() {
        assert_eq!(normalize_recipe(Some("router")), Some("router"));
        assert_eq!(
            normalize_recipe(Some("decision-model")),
            Some("decision-model")
        );
        assert_eq!(normalize_recipe(Some("secret-custom-name")), Some("other"));
        assert_eq!(normalize_provider(Some("LangFuse")), Some("langfuse"));
        assert_eq!(normalize_provider(Some("my-internal-host")), Some("other"));
        assert_eq!(normalize_format(Some("otel")), Some("otel"));
        assert_eq!(normalize_format(Some("/etc/passwd")), Some("other"));
    }

    #[test]
    fn corrupt_or_opted_out_state_is_never_silently_reenabled() {
        let dir = std::env::temp_dir().join(format!(
            "grad-telemetry-unit-{}",
            generate_uuid_v4().unwrap()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let corrupt = dir.join("corrupt.json");
        std::fs::write(&corrupt, "{not valid json").unwrap();
        assert!(matches!(
            load_state(&corrupt),
            LoadedState::UnreadableOrCorrupt
        ));

        let opted_out_no_id = dir.join("opted_out.json");
        std::fs::write(&opted_out_no_id, r#"{"enabled": false}"#).unwrap();
        match load_state(&opted_out_no_id) {
            LoadedState::Existing(s) => assert!(!s.enabled),
            _ => panic!("expected Existing(enabled=false)"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
