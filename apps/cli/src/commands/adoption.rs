use graphhelm_protocols::Diagnostic;

use crate::args::{AdoptionBackupArgs, AdoptionSetupArgs};
use crate::output::Outcome;

const COMMAND: &str = "setup";
const SOURCE: &str = "adoption-cli";
const REFUSED: &str = crate::error_codes::GHCLI029_ADOPTION_REFUSED;

pub(super) fn run(args: &AdoptionSetupArgs) -> Outcome {
    if let Some(path) = &args.plan {
        return reviewed(args, path);
    }
    if let Some(path) = &args.apply {
        return mutation(args, Some(path));
    }
    if args.recover.is_some() {
        return mutation(args, None);
    }
    if !args.install_observers.is_empty() {
        let (data, ok) =
            super::observers::install(&args.install_observers, &args.project, &args.home);
        if ok {
            return Outcome::success(COMMAND, data);
        }
        return Outcome::application(
            COMMAND,
            Diagnostic::error(
                REFUSED,
                format!("an observer install command failed: {data}"),
                "/observers/install",
                SOURCE,
            ),
        );
    }
    let provisioning = match super::init::describe(&crate::args::InitArgs {
        project: Some(args.project.clone()),
        bind: "127.0.0.1:8791".into(),
        key_id: "studio".into(),
        harness: vec![
            crate::args::Harness::ClaudeCode,
            crate::args::Harness::Codex,
        ],
    }) {
        Ok(description) => description,
        Err(_) => {
            return refused(graphhelm_protocols::adoption::AdoptionError {
                reason: graphhelm_protocols::adoption::AdoptionReason::InvalidConfiguration,
            });
        }
    };
    // The project entry pins the project identity; the user entry derives it from the host cwd.
    let registration = Registrations {
        project: provisioning.claude_registration(),
        user: provisioning.user_registration(),
    };
    let provisioning = provisioning.public_description();
    let result = (|| {
        use graphhelm_protocols::adoption::{AdoptionError, AdoptionReason};
        let inventory = graphhelm_host_adoption::inventory(&args.project, &args.home)?;
        if args.resolve.is_empty() {
            let plan = graphhelm_host_adoption::propose(&inventory)?;
            if let Some(out) = &args.out {
                graphhelm_host_adoption::write_private(out, &pretty(&plan)?)?;
            }
            return Ok(serde_json::json!({
                "inventory": inventory,
                "plan": plan,
                "provisioning": provisioning,
                "suggestedResolutions": suggestions(&inventory, args),
                "mcpProviders": mcp_providers(&inventory, args),
                "observers": super::observers::readiness(&args.project, &args.home),
            }));
        }
        // A resolved plan carries the reviewed after-bytes. They go to the private file only;
        // without --out there is nowhere safe to put them, so the run is refused before it reads
        // any replacement file.
        let out = args.out.as_deref().ok_or(AdoptionError {
            reason: AdoptionReason::InvalidConfiguration,
        })?;
        let mut resolutions = Vec::new();
        let mut already_applied = Vec::new();
        for text in &args.resolve {
            match parse_resolution(text, args, &registration, &inventory)? {
                // A current block still answers its item `keep`; it is also already applied.
                Some(resolution) => {
                    if resolution.decision == graphhelm_policy::adoption::Decision::Keep
                        && text.ends_with("=graphhelm-block")
                    {
                        already_applied.push(text.clone());
                    }
                    resolutions.push(resolution);
                }
                None => already_applied.push(text.clone()),
            }
        }
        // Some item already holds what it asks for and the rest are kept: a second run is a
        // no-op, not a refused empty plan. No plan file is written. A run of keeps alone is still
        // refused by `resolve`, because it never asked for a change.
        if !already_applied.is_empty()
            && resolutions
                .iter()
                .all(|resolution| resolution.decision == graphhelm_policy::adoption::Decision::Keep)
        {
            let kept: Vec<_> = resolutions
                .iter()
                .filter(|r| !already_applied.contains(&format!("{}=graphhelm-block", r.item)))
                .map(|r| r.item.clone())
                .collect();
            return Ok(serde_json::json!({
                "inventory": inventory,
                "plan": null,
                "provisioning": provisioning,
                "alreadyApplied": already_applied,
                "kept": kept,
            }));
        }
        let plan = graphhelm_host_adoption::resolve(&inventory, &resolutions)?;
        graphhelm_host_adoption::write_private(out, &pretty(&plan)?)?;
        let digest = plan["digest"].clone();
        Ok(serde_json::json!({
            "inventory": inventory,
            "plan": graphhelm_host_adoption::redact(plan),
            "provisioning": provisioning,
            "acceptance": {
                "mode": "explicit_digest",
                "digest": digest,
                "instruction": "The private plan file is written. Review it, then use --apply with that file, --state-root, and --accept with this exact digest. A pipe never confirms automatically.",
            }
        }))
    })();
    match result {
        Ok(data) => Outcome::success(COMMAND, data),
        Err(error) => refused(error),
    }
}

fn pretty(
    plan: &serde_json::Value,
) -> Result<Vec<u8>, graphhelm_protocols::adoption::AdoptionError> {
    let mut bytes = serde_json::to_vec_pretty(plan).map_err(|_| {
        graphhelm_protocols::adoption::AdoptionError {
            reason: graphhelm_protocols::adoption::AdoptionReason::LimitExceeded,
        }
    })?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// The instruction items `graphhelm-block` may target, and the MCP items `register-mcp` may.
/// `resolve` and `apply` enforce their own operable lists again; these lists only decide which
/// file the CLI reads to build the reviewed bytes.
const BLOCK_ITEMS: [&str; 6] = [
    "project/AGENTS.md",
    "project/CLAUDE.md",
    "project/.claude/CLAUDE.md",
    "project/CLAUDE.local.md",
    "home/AGENTS.md",
    "home/.claude/CLAUDE.md",
];
const MCP_ITEMS: [&str; 2] = ["home/.claude.json", "project/.mcp.json"];
/// The one settings file `enable-journey-review` may target: Claude Code's user settings.
const SETTINGS_ITEM: &str = "home/.claude/settings.json";

/// The reviewed after-bytes for `enable-journey-review`: the user settings with the journey-review
/// plugin enabled and the `graphhelm` marketplace declared. `None`: the settings already say it.
fn enable_journey_review(
    before: &[u8],
) -> Result<Option<Vec<u8>>, graphhelm_protocols::adoption::AdoptionError> {
    use graphhelm_protocols::adoption::{AdoptionError, AdoptionReason};
    let invalid = || AdoptionError {
        reason: AdoptionReason::InvalidConfiguration,
    };
    let bytes = before.strip_prefix(b"\xef\xbb\xbf").unwrap_or(before);
    let document: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    let Some(after) = graphhelm_host_adoption::hosts::claude::enable_journey_review(&document)?
    else {
        return Ok(None);
    };
    let mut after = serde_json::to_vec_pretty(&after).map_err(|_| invalid())?;
    after.push(b'\n');
    Ok(Some(after))
}

/// The marked block `graphhelm-block` keeps in an instruction file (#1323). The markers are what a
/// second run finds; everything outside them is the owner's and is carried over byte for byte. The
/// text avoids the words `apply`'s instruction guard treats as security lines, so a later revision
/// of the block can never be refused for dropping one of its own lines.
const BLOCK_BEGIN: &str = "<!-- graphhelm:begin -->";
const BLOCK_END: &str = "<!-- graphhelm:end -->";
const BLOCK_BODY: &str = "## GraphHelm and Keel

Maintained by `graphhelm setup` (`--resolve <item>=graphhelm-block`). Edit outside this block.

- For multi-step work use GraphHelm. Read and drive its state through the GraphHelm MCP tools (shown as `mcp__graphhelm__*` or `mcp__plugin_graphhelm_graphhelm__*`, depending on the host): `briefing`, `status`, `tasks`, `start`, `evidence`, `resume`. Use the `graphhelm` CLI for builds, checks and other work on the machine, or when that MCP server is not connected.
- Write code under Keel. When the project has a `KEEL.md` at its root, read it and the file for your step under `keel/` (`KEEL_PLAN.md`, `KEEL_EXEC.md`, `KEEL_REVIEW.md`, `KEEL_MERGE.md`) before any code work; they win over the digest below. Keel is proportional: docs or one-line fixes need nothing extra; a bounded code change names its paths, its promise and the command that proves it.
- Journey-Proven Development: work is done when an observer proves the user-visible promise.
- A project's own AGENTS.md or CLAUDE.md takes precedence over this block, except on what the `graphhelm` CLI can do: there, trust `graphhelm --help` over any text, this block included.
- `graphhelm keel check --diff <base>..<head> [--card <card.json>] [--prove-new-tests]` scores a change against its card; the diff starts at the merge-base.

Keel, in brief, for a project without `KEEL.md` (the full rules are the `keel:keel` skill of the `keel` plugin, when it is installed; read it only when this does not answer):

1. Stay inside the card and search on purpose: open what it names, then search for the specific symbol or caller; change only the paths the task needs, even when a file outside it has the same defect.
2. Add nothing unrequested: no helper, type, module, flag, dependency, file or test the task does not need. Extend an existing body or reuse a proven symbol before adding a type; a new interface needs a real caller (producer and consumer may land together).
3. Keep existing behaviour working: before editing shared code, find its other callers and what they rely on.
4. Prove the promise with the cheapest observer that proves it (unit, integration or end to end); prefer the one closest to the user-visible promise when it is affordable (a journey through the observer, the real CLI against a real Runtime, the real hook process). Run it red on the parent and green on the change. Every new test, whenever it was written, must turn red when the change is broken on purpose once and pass the `test-audit` skill's four questions.
5. Prove the promise with the smallest check that observes it; a proxy (another OS, a mock, an emulator, a cross-compile) is not an observation. Report passed, failed, skipped and unobserved separately; a later green never erases an earlier red.
6. When you cannot observe the promise here, change nothing, say what is missing, and end with `OBSERVER_MISSING: <what is missing>`. Never write \"verified\" for what you did not observe.
7. Stop when the promise is proven: no refactor, reformat or sweep beyond it.
8. Removing a test needs the `test-audit` skill's deletion record naming the observer that still covers its obligation.";

/// Inserts or refreshes the marked block. Idempotent: the output of a run is a fixed point. Line
/// endings follow the file (CRLF when the file already uses it). A begin marker with no end marker
/// after it is refused (`None`) rather than guessed at.
fn upsert_block(before: &str) -> Option<String> {
    let newline = if before.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let block = format!("{BLOCK_BEGIN}\n{BLOCK_BODY}\n{BLOCK_END}").replace('\n', newline);
    match before.find(BLOCK_BEGIN) {
        Some(start) => {
            let end = start + before[start..].find(BLOCK_END)? + BLOCK_END.len();
            Some(format!("{}{block}{}", &before[..start], &before[end..]))
        }
        None if before.is_empty() => Some(format!("{block}{newline}")),
        None => {
            let separator = if before.ends_with(newline) {
                newline.to_owned()
            } else {
                format!("{newline}{newline}")
            };
            Some(format!("{before}{separator}{block}{newline}"))
        }
    }
}

/// Sets `mcpServers.graphhelm` to `entry` and leaves every other key's value as it was. `None`
/// when the file already carries exactly this entry: there is nothing to register.
fn merge_registration(
    before: &[u8],
    entry: &serde_json::Value,
) -> Result<Option<Vec<u8>>, graphhelm_protocols::adoption::AdoptionError> {
    use graphhelm_protocols::adoption::{AdoptionError, AdoptionReason};
    let invalid = || AdoptionError {
        reason: AdoptionReason::InvalidConfiguration,
    };
    let bytes = before.strip_prefix(b"\xef\xbb\xbf").unwrap_or(before);
    let mut document: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    let servers = document
        .as_object_mut()
        .ok_or_else(invalid)?
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or_else(invalid)?;
    if servers.get("graphhelm") == Some(entry) {
        return Ok(None);
    }
    servers.insert("graphhelm".to_owned(), entry.clone());
    let mut after = serde_json::to_vec_pretty(&document).map_err(|_| invalid())?;
    after.push(b'\n');
    Ok(Some(after))
}

/// What `--dry-run` proposes on this machine: the user-scope MCP registration and the GraphHelm +
/// Keel block in each user instruction file that exists. Suggestions only; nothing is resolved
/// until the owner passes them back as `--resolve`.
fn eligible_plugin_contribution<'a>(
    inventory: &'a serde_json::Value,
    target_scope: &str,
) -> Option<&'a serde_json::Value> {
    let contributions = inventory["spec"]["hosts"]
        .as_array()?
        .iter()
        .find(|host| host["host"] == "claude")?["pluginContributions"]
        .as_array()?;
    let user = contributions
        .iter()
        .filter(|item| item["scope"] == "user")
        .collect::<Vec<_>>();
    let project = contributions
        .iter()
        .filter(|item| item["scope"] == "project")
        .collect::<Vec<_>>();
    if user.len() > 1 || (target_scope == "project" && project.len() > 1) {
        return None;
    }
    if target_scope == "user" {
        return user.first().copied();
    }
    let selected = project.first().or_else(|| user.first()).copied()?;
    let selected_name = selected["pluginName"].as_str()?;
    if user
        .iter()
        .chain(project.iter())
        .any(|item| item["pluginName"] != selected_name)
    {
        return None;
    }
    Some(selected)
}

fn suggestions(inventory: &serde_json::Value, args: &AdoptionSetupArgs) -> Vec<String> {
    let present = |id: &str| {
        inventory["spec"]["hosts"].as_array().is_some_and(|hosts| {
            hosts.iter().any(|host| {
                host["items"].as_array().is_some_and(|items| {
                    items
                        .iter()
                        .any(|item| item["id"] == id && item["status"] != "absent")
                })
            })
        })
    };
    let mut out = Vec::new();
    let user_plugin = eligible_plugin_contribution(inventory, "user").is_some();
    let project_plugin = eligible_plugin_contribution(inventory, "project").is_some();
    if present("home/.claude.json") && !user_plugin {
        out.push("home/.claude.json=register-mcp".to_owned());
    }
    if user_plugin && present("home/.claude.json/mcp/graphhelm") {
        out.push("home/.claude.json=use-plugin-mcp".to_owned());
    }
    if project_plugin && present("project/.mcp.json/mcp/graphhelm") {
        out.push("project/.mcp.json=use-plugin-mcp".to_owned());
    }
    let current = |id: &str| {
        item_path(id, args)
            .and_then(|path| read_bytes(&path).ok())
            .is_some_and(|before| {
                std::str::from_utf8(&before)
                    .ok()
                    .and_then(upsert_block)
                    .is_some_and(|after| after.as_bytes() == before.as_slice())
            })
    };
    // The journey-review plugin, until the user settings already enable it. Settings that are not
    // JSON, or that say `false` for it, are not suggested.
    if present(SETTINGS_ITEM)
        && item_path(SETTINGS_ITEM, args)
            .and_then(|path| read_bytes(&path).ok())
            .is_some_and(|before| enable_journey_review(&before).ok().flatten().is_some())
    {
        out.push(format!("{SETTINGS_ITEM}=enable-journey-review"));
    }
    let blocks = ["home/.claude/CLAUDE.md", "home/AGENTS.md"];
    // A current block is suggested only while something else still needs work: its item must
    // still be answered then, and alone it has nothing left to do.
    let pending = !out.is_empty() || blocks.iter().any(|id| present(id) && !current(id));
    for id in blocks {
        if present(id) && (pending || !current(id)) {
            out.push(format!("{id}=graphhelm-block"));
        }
    }
    out
}

/// Every GraphHelm MCP provider a Claude Code session opened in `--project` starts: the
/// `graphhelm` entry of the user and project registration files and each enabled GraphHelm plugin
/// contribution (a plugin installed at two scopes is one provider). Each says which Runtime it
/// routes to: `active-project` (derived from the session's directory), `this-project`,
/// `other-project` (pinned elsewhere: this project would talk to another project's Runtime) or
/// `unknown`. More than one provider is reported as `duplicate`; nothing is changed here, the
/// existing `register-mcp` and `use-plugin-mcp` resolutions converge it through a reviewed,
/// backed-up plan. A pinned path is compared, never echoed.
fn mcp_providers(inventory: &serde_json::Value, args: &AdoptionSetupArgs) -> serde_json::Value {
    let same = |a: &std::path::Path, b: &std::path::Path| match (
        std::fs::canonicalize(a),
        std::fs::canonicalize(b),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    };
    let routing = |entry: &serde_json::Value| -> &'static str {
        let Some(list) = entry.get("args").and_then(serde_json::Value::as_array) else {
            return "unknown";
        };
        let list = list
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>();
        match list.iter().position(|a| *a == "--project") {
            Some(at) => match list.get(at + 1).copied() {
                Some("." | "${GRAPHHELM_PROJECT:-.}") => "active-project",
                Some(path) if same(std::path::Path::new(path), &args.project) => "this-project",
                Some(_) => "other-project",
                None => "unknown",
            },
            None if list.contains(&"--discover") => "active-project",
            None => "unknown",
        }
    };
    let mut providers = Vec::new();
    for (item, scope) in [
        ("home/.claude.json", "user"),
        ("project/.mcp.json", "project"),
    ] {
        let entry = item_path(item, args)
            .and_then(|path| read_bytes(&path).ok())
            .and_then(|bytes| {
                let body = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
                serde_json::from_slice::<serde_json::Value>(body).ok()
            })
            .and_then(|document| document.get("mcpServers")?.get("graphhelm").cloned());
        if let Some(entry) = entry {
            providers.push(serde_json::json!({
                "source": item,
                "scope": scope,
                "routing": routing(&entry),
            }));
        }
    }
    let mut plugins = std::collections::BTreeMap::new();
    if let Some(contributions) = inventory["spec"]["hosts"]
        .as_array()
        .and_then(|hosts| hosts.iter().find(|host| host["host"] == "claude"))
        .and_then(|host| host["pluginContributions"].as_array())
    {
        for contribution in contributions {
            if let Some(name) = contribution["pluginName"].as_str() {
                let scope = contribution["scope"].as_str().unwrap_or("user");
                let kept = plugins.entry(name.to_owned()).or_insert(scope);
                if scope == "project" {
                    *kept = scope;
                }
            }
        }
    }
    for (name, scope) in plugins {
        providers.push(serde_json::json!({
            "source": format!("plugin:{name}"),
            "scope": scope,
            "routing": "active-project",
        }));
    }
    let misrouted = providers.iter().any(|provider| {
        provider["routing"] == "other-project"
            || (provider["scope"] == "user" && provider["routing"] == "this-project")
    });
    serde_json::json!({
        "count": providers.len(),
        "duplicate": providers.len() > 1,
        "misrouted": misrouted,
        "providers": providers,
    })
}

/// The file an item id names: `home/<path>` under `--home`, `project/<path>` under `--project`.
fn item_path(item: &str, args: &AdoptionSetupArgs) -> Option<std::path::PathBuf> {
    if let Some(path) = item.strip_prefix("home/") {
        return Some(args.home.join(path));
    }
    item.strip_prefix("project/")
        .map(|path| args.project.join(path))
}

/// `<item>=keep`, `<item>=replace:<file>`, `<item>=graphhelm-block` or `<item>=register-mcp`.
/// Every file is read with the same bound as a plan. The two generated decisions build the
/// reviewed after-bytes from the item's current bytes, so they travel the same digest, `--out`,
/// `--plan` and `--accept` path as a hand-written replacement, and a source that moves before
/// `--apply` is refused as stale. `None`: the MCP item already carries this exact registration,
/// so there is nothing to decide; a block that is already current becomes `keep`.
/// The two `register-mcp` entries: the project file names its project root, while the user file
/// uses the host's active working directory to select the project.
struct Registrations {
    project: serde_json::Value,
    user: serde_json::Value,
}

fn remove_registration(
    before: &[u8],
) -> Result<Option<Vec<u8>>, graphhelm_protocols::adoption::AdoptionError> {
    use graphhelm_protocols::adoption::{AdoptionError, AdoptionReason};
    let invalid = || AdoptionError {
        reason: AdoptionReason::InvalidConfiguration,
    };
    let bytes = before.strip_prefix(b"\xef\xbb\xbf").unwrap_or(before);
    let mut document: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    let map = document.as_object_mut().ok_or_else(invalid)?;
    let servers = map
        .get_mut("mcpServers")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(invalid)?;
    let entry = servers.get("graphhelm").ok_or_else(invalid)?;
    if !graphhelm_host_adoption::is_graphhelm_registration(entry) {
        return Err(invalid());
    }
    servers.remove("graphhelm");
    if servers.is_empty() {
        map.remove("mcpServers");
    }
    let mut after = serde_json::to_vec_pretty(&document).map_err(|_| invalid())?;
    after.push(b'\n');
    Ok(Some(after))
}

fn parse_resolution(
    text: &str,
    args: &AdoptionSetupArgs,
    registrations: &Registrations,
    inventory: &serde_json::Value,
) -> Result<Option<graphhelm_host_adoption::Resolution>, graphhelm_protocols::adoption::AdoptionError>
{
    use graphhelm_policy::adoption::Decision;
    use graphhelm_protocols::adoption::{AdoptionError, AdoptionReason};
    let invalid = || AdoptionError {
        reason: AdoptionReason::InvalidConfiguration,
    };
    let (item, decision) = text.split_once('=').ok_or_else(invalid)?;
    if item.is_empty() || item.len() > 4096 {
        return Err(invalid());
    }
    let resolution = |decision, after| graphhelm_host_adoption::Resolution {
        item: item.to_owned(),
        decision,
        after,
        guard: None,
    };
    match decision {
        "keep" => Ok(Some(resolution(Decision::Keep, None))),
        "graphhelm-block" => {
            if !BLOCK_ITEMS.contains(&item) {
                return Err(invalid());
            }
            let before = read_bytes(&item_path(item, args).ok_or_else(invalid)?)?;
            let text = std::str::from_utf8(&before).map_err(|_| invalid())?;
            let after = upsert_block(text).ok_or_else(invalid)?;
            Ok(Some(if after.as_bytes() == before.as_slice() {
                resolution(Decision::Keep, None)
            } else {
                resolution(Decision::Replace, Some(after.into_bytes()))
            }))
        }
        "register-mcp" => {
            if !MCP_ITEMS.contains(&item) {
                return Err(invalid());
            }
            let registration = if item.starts_with("home/") {
                &registrations.user
            } else {
                &registrations.project
            };
            let before = read_bytes(&item_path(item, args).ok_or_else(invalid)?)?;
            Ok(merge_registration(&before, registration)?
                .map(|after| resolution(Decision::Replace, Some(after))))
        }
        "enable-journey-review" => {
            if item != SETTINGS_ITEM {
                return Err(invalid());
            }
            let before = read_bytes(&item_path(item, args).ok_or_else(invalid)?)?;
            Ok(enable_journey_review(&before)?
                .map(|after| resolution(Decision::Replace, Some(after))))
        }
        "use-plugin-mcp" => {
            if item != "home/.claude.json" && item != "project/.mcp.json" {
                return Err(invalid());
            }
            let target_scope = if item.starts_with("home/") {
                "user"
            } else {
                "project"
            };
            let contribution =
                eligible_plugin_contribution(inventory, target_scope).ok_or_else(invalid)?;
            let before = read_bytes(&item_path(item, args).ok_or_else(invalid)?)?;
            let after = remove_registration(&before)?.ok_or_else(invalid)?;
            let mut guard = contribution.clone();
            guard["targetScope"] = serde_json::json!(target_scope);
            Ok(Some(graphhelm_host_adoption::Resolution {
                item: item.to_owned(),
                decision: Decision::Replace,
                after: Some(after),
                guard: Some(guard),
            }))
        }
        _ => {
            let file = decision.strip_prefix("replace:").ok_or_else(invalid)?;
            if file.is_empty() {
                return Err(invalid());
            }
            Ok(Some(resolution(
                Decision::Replace,
                Some(read_bytes(std::path::Path::new(file))?),
            )))
        }
    }
}

fn read_bytes(
    path: &std::path::Path,
) -> Result<Vec<u8>, graphhelm_protocols::adoption::AdoptionError> {
    use graphhelm_protocols::adoption::{AdoptionError, AdoptionReason};
    use std::io::Read;
    const MAX: u64 = 4 * 1024 * 1024;
    let invalid = || AdoptionError {
        reason: AdoptionReason::InvalidConfiguration,
    };
    let metadata = std::fs::symlink_metadata(path).map_err(|_| invalid())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > MAX {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| invalid())?
        .take(MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() as u64 > MAX {
        return Err(invalid());
    }
    Ok(bytes)
}

fn read_document(
    path: &std::path::Path,
) -> Result<serde_json::Value, graphhelm_protocols::adoption::AdoptionError> {
    use graphhelm_protocols::adoption::{AdoptionError, AdoptionReason};
    use std::io::Read;
    let invalid = || AdoptionError {
        reason: AdoptionReason::InvalidConfiguration,
    };
    let metadata = std::fs::symlink_metadata(path).map_err(|_| invalid())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 4 * 1024 * 1024
    {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| invalid())?
        .take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err(invalid());
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid())
}

fn reviewed(args: &AdoptionSetupArgs, path: &std::path::Path) -> Outcome {
    use graphhelm_protocols::adoption::{AdoptionError, AdoptionReason};
    let result = (|| {
        let plan = read_document(path)?;
        let mut payload = plan.clone();
        payload
            .as_object_mut()
            .ok_or(AdoptionError {
                reason: AdoptionReason::InvalidConfiguration,
            })?
            .remove("digest");
        let actual =
            graphhelm_schema_evolution::schema_digest(&payload).map_err(|_| AdoptionError {
                reason: AdoptionReason::LimitExceeded,
            })?;
        if plan["digest"] != actual.as_str() {
            return Err(AdoptionError {
                reason: AdoptionReason::ReviewRequired,
            });
        }
        if !graphhelm_schema::validate_adoption_plan(&plan).is_empty()
            || plan["spec"]["rootBindings"]
                != graphhelm_host_adoption::root_bindings(&args.project, &args.home)?
        {
            return Err(AdoptionError {
                reason: AdoptionReason::PlanStale,
            });
        }
        if let Some(path) = &args.verify {
            let receipt = read_document(path)?;
            graphhelm_host_adoption::verify_activation_at(
                args.state_root.as_deref().ok_or(AdoptionError {
                    reason: AdoptionReason::InvalidConfiguration,
                })?,
                &plan,
                &receipt,
            )
            .map(|receipt| serde_json::json!({"receipt":receipt}))
        } else {
            Ok(
                serde_json::json!({"plan":preview(&plan),"acceptance":{"mode":"explicit_digest","instruction":"This is a redacted view: operation contents are shown only as digests and byte lengths. Review the private plan file itself for the full text, then use --apply with that file and --accept with this exact digest. A pipe never confirms automatically."}}),
            )
        }
    })();
    match result {
        Ok(data) => Outcome::success(COMMAND, data),
        Err(error) => refused(error),
    }
}

/// #1208: the `--plan` preview of a sealed plan. The plan file is private — it carries the full
/// `after` text of every instruction file and setting the owner resolved — so the envelope (and
/// the rendered face, which reads only the envelope) gets an allow-listed view instead of the
/// document: enough to review and to accept (`digest`), never an `after` body. A field the plan
/// grows later is not printed until it is named here. `host.program` is named: it is the program
/// `--apply` runs, a path rather than a secret, and a digest accepted without it is accepted blind.
/// For the same reason a project `.mcp.json` operation carries `registration` (see
/// [`registration`]): the binary the host will start, read out of an otherwise redacted `after`.
fn preview(plan: &serde_json::Value) -> serde_json::Value {
    use serde_json::{Value, json};
    let pick = |value: &Value, fields: &[&str]| -> Value {
        Value::Object(
            fields
                .iter()
                .filter_map(|field| value.get(*field).map(|v| ((*field).to_owned(), v.clone())))
                .collect(),
        )
    };
    let each = |pointer: &str, fields: &[&str]| -> Value {
        plan.pointer(pointer)
            .and_then(Value::as_array)
            .map(|rows| rows.iter().map(|row| pick(row, fields)).collect())
            .unwrap_or_default()
    };
    let spec = &plan["spec"];
    let operations = spec["operations"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    let mut view = pick(
                        row,
                        &[
                            "root",
                            "path",
                            "beforeDigest",
                            "afterDigest",
                            "disableSkills",
                        ],
                    );
                    view["afterBytes"] = json!(row["after"].as_str().map(str::len));
                    if (row["root"] == "project" && row["path"] == ".mcp.json")
                        || (row["root"] == "home" && row["path"] == ".claude.json")
                    {
                        view["registration"] = registration(&row["after"]);
                    }
                    view
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json!({
        "apiVersion": plan["apiVersion"],
        "kind": plan["kind"],
        "id": plan["id"],
        "digest": plan["digest"],
        "redacted": true,
        "spec": {
            "coverage": spec["coverage"],
            "scopes": spec["scopes"],
            "hostBoundary": spec["hostBoundary"],
            "host": pick(&spec["host"], &["name", "version", "program", "mode"]),
            "packages": each("/spec/packages", &["id", "version", "digest"]),
            "decisions": each("/spec/decisions", &["operationIndex", "item", "decision", "protected"]),
            "review": each("/spec/review", &["item", "decision"]),
            "operations": operations,
        }
    })
}

/// #1208: the one part of a project `.mcp.json` `after` the preview may show — the `command` and
/// `args` of `mcpServers.graphhelm`, the program the host will start when it opens the project.
/// Nothing else in that file is read out (another server's `env` can hold a credential). The entry
/// is shown only when the shape check `--apply` enforces accepts it
/// ([`graphhelm_host_adoption::is_graphhelm_registration`]); an entry that check refuses shows as
/// `refused` and none of its values (an unknown flag can carry a credential). When the entry
/// cannot be read at all the preview says `unreadable` instead of saying nothing, so an approver
/// never mistakes a missing line for a harmless one.
fn registration(after: &serde_json::Value) -> serde_json::Value {
    use serde_json::{Value, json};
    let read = || -> Option<Value> {
        let text = after.as_str()?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let file: Value = serde_json::from_str(text).ok()?;
        let entry = file.get("mcpServers")?.get("graphhelm")?;
        let command = entry.get("command")?.as_str()?;
        let args = entry
            .get("args")?
            .as_array()?
            .iter()
            .map(|arg| arg.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        if !graphhelm_host_adoption::is_graphhelm_registration(entry) {
            return Some(json!("refused"));
        }
        Some(json!({"command": command, "args": args}))
    };
    read().unwrap_or_else(|| json!("unreadable"))
}

pub(super) fn backup(args: &AdoptionBackupArgs) -> Outcome {
    match graphhelm_host_adoption::backup(&args.project, &args.home, &args.state_root) {
        Ok(receipt) => Outcome::success(COMMAND_BACKUP, serde_json::json!({"receipt": receipt})),
        Err(error) => Outcome::domain(
            COMMAND_BACKUP,
            vec![Diagnostic::error(
                REFUSED,
                error.to_string(),
                error.reason.pointer(),
                SOURCE,
            )],
        ),
    }
}

const COMMAND_BACKUP: &str = "backup";

fn refused(error: graphhelm_protocols::adoption::AdoptionError) -> Outcome {
    Outcome::domain(
        COMMAND,
        vec![Diagnostic::error(
            REFUSED,
            error.to_string(),
            error.reason.pointer(),
            SOURCE,
        )],
    )
}

fn mutation(args: &AdoptionSetupArgs, plan_path: Option<&std::path::PathBuf>) -> Outcome {
    use graphhelm_protocols::adoption::{AdoptionError, AdoptionReason};
    use std::io::Read;
    let result = (|| {
        let state = args.state_root.as_deref().ok_or(AdoptionError {
            reason: AdoptionReason::InvalidConfiguration,
        })?;
        if let Some(path) = plan_path {
            const MAX_PLAN_BYTES: u64 = 4 * 1024 * 1024;
            let metadata = std::fs::symlink_metadata(path).map_err(|_| AdoptionError {
                reason: AdoptionReason::InvalidConfiguration,
            })?;
            if !metadata.is_file()
                || metadata.file_type().is_symlink()
                || metadata.len() > MAX_PLAN_BYTES
            {
                return Err(AdoptionError {
                    reason: AdoptionReason::LimitExceeded,
                });
            }
            let file = std::fs::File::open(path).map_err(|_| AdoptionError {
                reason: AdoptionReason::InvalidConfiguration,
            })?;
            let mut bytes = Vec::new();
            file.take(MAX_PLAN_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| AdoptionError {
                    reason: AdoptionReason::InvalidConfiguration,
                })?;
            if bytes.len() as u64 > MAX_PLAN_BYTES {
                return Err(AdoptionError {
                    reason: AdoptionReason::LimitExceeded,
                });
            }
            let plan = serde_json::from_slice(&bytes).map_err(|_| AdoptionError {
                reason: AdoptionReason::InvalidConfiguration,
            })?;
            graphhelm_host_adoption::apply_with_packages(
                &args.project,
                &args.home,
                state,
                &plan,
                args.accept.as_deref().unwrap_or(""),
                &args.packages,
            )
        } else {
            graphhelm_host_adoption::recover(state, args.recover.as_deref().unwrap_or(""))
        }
    })();
    match result {
        Ok(receipt) => Outcome::success(COMMAND, serde_json::json!({"receipt": receipt})),
        Err(error) => refused(error),
    }
}

pub(super) fn restore(args: &crate::args::AdoptionRestoreArgs) -> Outcome {
    use graphhelm_protocols::adoption::{AdoptionError, AdoptionReason};
    use std::io::Read;
    let result = (|| {
        if let Some(id) = &args.recover {
            return graphhelm_host_adoption::recover(&args.state_root, id)
                .map(|receipt| serde_json::json!({"receipt":receipt}));
        }
        if let Some(path) = &args.apply {
            let invalid = || AdoptionError {
                reason: AdoptionReason::InvalidConfiguration,
            };
            let metadata = std::fs::symlink_metadata(path).map_err(|_| invalid())?;
            if !metadata.is_file()
                || metadata.file_type().is_symlink()
                || metadata.len() > 4 * 1024 * 1024
            {
                return Err(invalid());
            }
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .map_err(|_| invalid())?
                .take(4 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| invalid())?;
            if bytes.len() > 4 * 1024 * 1024 {
                return Err(invalid());
            }
            let plan = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            graphhelm_host_adoption::apply_restore(
                &args.state_root,
                &plan,
                args.accept.as_deref().unwrap_or(""),
            )
            .map(|receipt| serde_json::json!({"receipt":receipt}))
        } else {
            graphhelm_host_adoption::plan_restore(&args.state_root, &args.backup)
                .map(|plan| serde_json::json!({"plan":plan}))
        }
    })();
    match result {
        Ok(data) if data["receipt"]["spec"]["state"] == "recovery_required" => {
            let error = AdoptionError {
                reason: AdoptionReason::RecoveryRequired,
            };
            let mut outcome = Outcome::domain(
                "restore",
                vec![Diagnostic::error(
                    REFUSED,
                    error.to_string(),
                    error.reason.pointer(),
                    SOURCE,
                )],
            );
            outcome.output.data = Some(data);
            outcome
        }
        Ok(data) => Outcome::success("restore", data),
        Err(error) => Outcome::domain(
            "restore",
            vec![Diagnostic::error(
                REFUSED,
                error.to_string(),
                error.reason.pointer(),
                SOURCE,
            )],
        ),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// #1323: a stale block (an older body between the markers) is replaced in place, the owner's
    /// text on both sides survives, the result is a fixed point, and a begin marker with no end
    /// marker is refused instead of truncating the file.
    #[test]
    fn the_user_block_refreshes_in_place_and_refuses_an_unterminated_marker() {
        let stale = format!(
            "top\n{}\nold body\n{}\nbottom\n",
            super::BLOCK_BEGIN,
            super::BLOCK_END
        );
        let fresh = super::upsert_block(&stale).unwrap();
        assert!(fresh.starts_with("top\n<!-- graphhelm:begin -->\n## GraphHelm and Keel\n"));
        assert!(
            fresh.ends_with("<!-- graphhelm:end -->\nbottom\n"),
            "{fresh}"
        );
        assert!(!fresh.contains("old body"));
        assert_eq!(super::upsert_block(&fresh).unwrap(), fresh);
        let appended = super::upsert_block("no newline at end").unwrap();
        assert!(appended.starts_with("no newline at end\n\n<!-- graphhelm:begin -->"));
        assert_eq!(super::upsert_block(&appended).unwrap(), appended);
        assert!(super::upsert_block(&format!("a\n{}\nno end\n", super::BLOCK_BEGIN)).is_none());
    }

    /// The rendered face of `--plan` (a terminal, no `--json`) cannot be reached from a piped test
    /// process, so it is held here: the preview built from a plan whose `after` carries a sentinel
    /// renders the path, the digests, the byte length and the program `--apply` runs, and never the
    /// sentinel.
    #[test]
    fn the_rendered_plan_preview_names_the_operation_and_never_its_contents() {
        let sentinel = "PRIVATE-AFTER-SENTINEL-1208";
        let after = format!("GraphHelm JPD\n{sentinel}\n");
        let digest = format!("sha256:{}", "1".repeat(64));
        let program = "/home/owner/tools/codex";
        let plan = json!({"apiVersion":"p50.dev/adoption/v1","kind":"AdoptionPlan","id":"unit",
            "digest":digest,
            "spec":{"coverage":"complete","scopes":["project"],"packages":[],"hostBoundary":"quiescent",
            "host":{"name":"codex","version":"0.114.0","program":program},
            "decisions":[{"operationIndex":0,"decision":"replace","protected":false}],
            "operations":[{"root":"project","path":"AGENTS.md","beforeDigest":"b".repeat(64),
                "afterDigest":"a".repeat(64),"after":after}]}});
        assert!(
            plan.to_string().contains(sentinel),
            "control: the input carries it"
        );
        let output = crate::output::Outcome::success(
            super::COMMAND,
            json!({"plan": super::preview(&plan), "acceptance": {"instruction": "review"}}),
        )
        .output;
        let rendered = crate::human::render(&output, crate::palette::Palette::plain()).unwrap();
        let envelope = serde_json::to_string(&output).unwrap();
        for face in [&rendered, &envelope] {
            assert!(!face.contains(sentinel), "{face}");
            assert!(face.contains(program), "{face}");
            assert!(face.contains("AGENTS.md"), "{face}");
            assert!(face.contains(&"a".repeat(64)), "{face}");
            assert!(face.contains(&digest), "{face}");
        }
        assert!(
            rendered.contains(&format!("({} bytes)", after.len())),
            "{rendered}"
        );
        assert!(
            rendered.contains(&format!("Runs: \"{program}\"\n")),
            "{rendered}"
        );
    }

    /// Both faces of a preview over a plan with one project `.mcp.json` operation.
    fn mcp_faces(after: &str) -> (String, String) {
        let plan = json!({"apiVersion":"p50.dev/adoption/v1","kind":"AdoptionPlan","id":"unit",
            "digest":format!("sha256:{}", "1".repeat(64)),
            "spec":{"coverage":"complete","scopes":["project"],"packages":[],"hostBoundary":"quiescent",
            "host":{"name":"claude","version":"2.1.265"},
            "decisions":[{"operationIndex":0,"decision":"replace","protected":false}],
            "operations":[{"root":"project","path":".mcp.json","beforeDigest":"b".repeat(64),
                "afterDigest":"a".repeat(64),"after":after}]}});
        let output = crate::output::Outcome::success(
            super::COMMAND,
            json!({"plan": super::preview(&plan), "acceptance": {"instruction": "review"}}),
        )
        .output;
        (
            crate::human::render(&output, crate::palette::Palette::plain()).unwrap(),
            serde_json::to_string(&output).unwrap(),
        )
    }

    /// #1208 after #1281: `--apply` may register `mcpServers.graphhelm` in the project `.mcp.json`,
    /// which the host starts when it opens the project. The preview shows the command and args the
    /// plan sets, in both faces, and nothing else from that file: a sentinel in another server's
    /// `env` stays out.
    #[test]
    fn the_plan_preview_shows_the_mcp_registration_and_nothing_else_of_the_file() {
        let sentinel = "PRIVATE-MCP-SENTINEL-1208";
        let command = INIT_COMMAND;
        let args = [
            "mcp",
            "--url",
            "http://127.0.0.1:7433",
            "--token-file",
            "/home/owner/.graphhelm/token",
            "--actor",
            "owner",
        ];
        let after = serde_json::to_string_pretty(&json!({"mcpServers":{
            "graphhelm":{"command":command,"args":args},
            "other":{"command":"other-server","env":{"API_KEY":sentinel}}}}))
        .unwrap();
        assert!(after.contains(sentinel), "control: the input carries it");
        let (rendered, envelope) = mcp_faces(&after);
        for face in [&rendered, &envelope] {
            assert!(!face.contains(sentinel), "{face}");
            assert!(!face.contains("other-server"), "{face}");
            assert!(face.contains(command), "{face}");
            for arg in args {
                assert!(face.contains(arg), "{arg}: {face}");
            }
        }
        let quoted: Vec<String> = args.iter().map(|arg| format!("\"{arg}\"")).collect();
        assert!(
            rendered.contains(&format!(
                "Registers MCP: \"{command}\" {}\n",
                quoted.join(" ")
            )),
            "{rendered}"
        );
        let envelope: serde_json::Value = serde_json::from_str(&envelope).unwrap();
        assert_eq!(
            envelope["data"]["plan"]["spec"]["operations"][0]["registration"],
            json!({"command": command, "args": args})
        );
    }

    /// An absolute path to a `graphhelm` binary on the platform the test runs on: the shape
    /// `graphhelm init` writes, which the `--apply` check accepts.
    const INIT_COMMAND: &str = if cfg!(windows) {
        "C:/Users/owner/bin/graphhelm.exe"
    } else {
        "/home/owner/bin/graphhelm"
    };

    /// #1208 follow-up to #1288: the preview shows a registration only when the shape check
    /// `--apply` enforces accepts it. An entry that check refuses (here an unknown flag carrying a
    /// credential, or a relative command) shows `refused` in both faces, and none of its values.
    #[test]
    fn a_registration_the_apply_check_refuses_shows_refused_and_none_of_its_values() {
        let sentinel = "PRIVATE-MCP-SENTINEL-1208";
        for entry in [
            json!({"command": INIT_COMMAND, "args": ["mcp", "--api-key", sentinel]}),
            json!({"command": INIT_COMMAND, "args": ["mcp", "--actor", "owner", sentinel]}),
            json!({"command": format!("bin/graphhelm-{sentinel}"), "args": ["mcp"]}),
            json!({"command": INIT_COMMAND, "args": ["mcp"], "env": {"TOKEN": sentinel}}),
            // `--url` must be a loopback Runtime URL: no userinfo, no other host, no other scheme.
            json!({"command": INIT_COMMAND,
                "args": ["mcp", "--url", format!("http://user:{sentinel}@127.0.0.1:7433")]}),
            json!({"command": INIT_COMMAND,
                "args": ["mcp", "--url", format!("http://{sentinel}.evil.example:7433")]}),
            json!({"command": INIT_COMMAND, "args": ["mcp", "--url", format!("file:///{sentinel}")]}),
        ] {
            assert!(
                !graphhelm_host_adoption::is_graphhelm_registration(&entry),
                "control: the apply check refuses {entry}"
            );
            let after =
                serde_json::to_string(&json!({"mcpServers": {"graphhelm": entry}})).unwrap();
            let (rendered, envelope) = mcp_faces(&after);
            assert!(rendered.contains("Registers MCP: refused\n"), "{rendered}");
            for face in [&rendered, &envelope] {
                assert!(!face.contains(sentinel), "{face}");
                assert!(
                    !face.contains("graphhelm.exe") && !face.contains("/bin/"),
                    "{face}"
                );
            }
            let envelope: serde_json::Value = serde_json::from_str(&envelope).unwrap();
            assert_eq!(
                envelope["data"]["plan"]["spec"]["operations"][0]["registration"], "refused",
                "{after}"
            );
        }
    }

    /// An `.mcp.json` `after` the preview cannot read as a registration says so, in both faces,
    /// rather than printing no line an approver could read as "nothing registered".
    #[test]
    fn an_unreadable_mcp_registration_is_named_not_omitted() {
        for after in [
            "not json PRIVATE-MCP-SENTINEL-1208",
            r#"{"mcpServers":{"other":{"command":"x"}}}"#,
            r#"{"mcpServers":{"graphhelm":{"command":["sh"],"args":[]}}}"#,
        ] {
            let (rendered, envelope) = mcp_faces(after);
            assert!(
                rendered.contains("Registers MCP: unreadable\n"),
                "{rendered}"
            );
            let envelope: serde_json::Value = serde_json::from_str(&envelope).unwrap();
            assert_eq!(
                envelope["data"]["plan"]["spec"]["operations"][0]["registration"], "unreadable",
                "{after}"
            );
            assert!(
                !rendered.contains("PRIVATE-MCP-SENTINEL-1208"),
                "{rendered}"
            );
        }
    }
}
