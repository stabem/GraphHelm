//! Keel: the deterministic half of the development model (#1212).
//!
//! A keel is laid before any plank and is the part of the hull that resists drift. This module is
//! that part for code written by agents: it RECEIVES a unified diff and a versioned policy, and
//! returns what the diff SPENDS of the node's write surface (new modules, types, public functions,
//! dependencies, tests), which budgets it exceeds, and what mode the offending seat is in after
//! its history. No LLM, no filesystem, no clock: the same diff and the same policy always give the
//! same answer, which is what makes a refusal replayable and a penalty auditable.
//!
//! **What this is NOT, stated so the reader does not oversell it.** It is a line grammar over a
//! diff, not a parser. It counts declarations it can recognise from a single added line in Rust,
//! TypeScript/JavaScript and Python; it does not see a function grow inside an existing body
//! (the "inward sprawl" twin is bounded here only by the per-file added-line cap), it does not
//! resolve re-exports, macros or dynamic attributes, and it reads dependency manifests by section
//! heading. Every one of those is a SEALED LIMIT named in `keel.yaml`; a reader who needs the
//! stronger claim writes the parser and the pathogen that fails without it.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// The write surface a node may spend, per kind. Zero is a valid budget and means "none".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SurfaceBudget {
    pub new_module: u32,
    pub new_type: u32,
    pub new_public_fn: u32,
    pub new_dependency: u32,
    pub new_test: u32,
}

impl SurfaceBudget {
    const fn get(&self, debit: Debit) -> u32 {
        match debit {
            Debit::NewModule => self.new_module,
            Debit::NewType => self.new_type,
            Debit::NewPublicFn => self.new_public_fn,
            Debit::NewDependency => self.new_dependency,
            Debit::NewTest => self.new_test,
        }
    }

    /// Component-wise sum, saturating: an allowance never wraps a budget to zero.
    #[must_use]
    pub const fn plus(self, other: Self) -> Self {
        Self {
            new_module: self.new_module.saturating_add(other.new_module),
            new_type: self.new_type.saturating_add(other.new_type),
            new_public_fn: self.new_public_fn.saturating_add(other.new_public_fn),
            new_dependency: self.new_dependency.saturating_add(other.new_dependency),
            new_test: self.new_test.saturating_add(other.new_test),
        }
    }

    /// Component-wise minimum: an allowance may not exceed the policy's ceiling.
    #[must_use]
    pub fn capped_by(self, ceiling: Self) -> Self {
        Self {
            new_module: self.new_module.min(ceiling.new_module),
            new_type: self.new_type.min(ceiling.new_type),
            new_public_fn: self.new_public_fn.min(ceiling.new_public_fn),
            new_dependency: self.new_dependency.min(ceiling.new_dependency),
            new_test: self.new_test.min(ceiling.new_test),
        }
    }
}

/// The per-file cap that stands in for the parser this slice does not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BodyLimits {
    /// Added lines a single file may receive in one diff. Above it the change is refused as
    /// `keel.body.oversized_change`: a promise that needs more than this is two promises.
    pub max_file_lines_delta: u32,
}

/// How drift changes what a seat may write next. Strikes and credits are folded over the last
/// `window_nodes` records; every `strikes_per_rung` net strikes drop the seat one rung.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Ladder {
    /// Off until a controlled comparison shows the ladder adds value over guidance alone (owner
    /// decision 2026-09-23, paper section 7a). While off, [`effective_mode`] is always `Full`; the
    /// fold in [`ladder`] still runs, so the rung is measured and reported, never applied.
    pub enabled: bool,
    pub strikes_per_rung: u32,
    pub credit_per_proven_promise: u32,
    pub window_nodes: u32,
}

/// The contract card bounds: what an agent loads instead of the tree must stay loadable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardLimits {
    pub max_scope_paths: u32,
    pub max_exported_symbols: u32,
    pub max_card_bytes: u32,
}

/// Whether count-based rules (surface budgets, the per-file cap) block or only report.
///
/// Counts are signals for the reviewer by default: a hard quota invites an agent to inflate one
/// function or drop a test to stay under a number. Objective contracts (an unparseable diff, a card
/// scope that is not a list of paths) block in either mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Enforcement {
    Signal,
    Block,
}

/// The whole versioned rules file. `version` travels with every verdict.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeelPolicy {
    pub version: String,
    pub card: CardLimits,
    pub surface: SurfaceBudget,
    pub max_allowance: SurfaceBudget,
    pub body: BodyLimits,
    pub surface_enforcement: Enforcement,
    pub ladder: Ladder,
    /// 1.4.0 (#382): a diff path touching a compiled journey's screen is user-visible, and its
    /// proof is the journey replayed green at the head. Read by `keel check`'s journey signals.
    #[serde(default)]
    pub journey_first: bool,
    /// 1.4.0 (#382): invisible-invariant classes and their paths. A diff path that equals, is
    /// under or contains one reports `keel.invariant.<class>`: Law 3 applies in full there.
    #[serde(default)]
    pub invariants: std::collections::BTreeMap<String, Vec<String>>,
    /// 1.5.0 (#382 phase B): the task planner's per-class rules (`keel plan`).
    #[serde(default)]
    pub plan: Option<crate::keel_plan::PlanRules>,
}

/// What a diff spends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Debit {
    NewModule,
    NewType,
    NewPublicFn,
    NewDependency,
    NewTest,
}

impl Debit {
    const ALL: [Self; 5] = [
        Self::NewModule,
        Self::NewType,
        Self::NewPublicFn,
        Self::NewDependency,
        Self::NewTest,
    ];

    /// The rule id a budget overrun is reported under.
    #[must_use]
    pub const fn over_budget_rule(self) -> &'static str {
        match self {
            Self::NewModule => "keel.surface.new_module_over_budget",
            Self::NewType => "keel.surface.new_type_over_budget",
            Self::NewPublicFn => "keel.surface.new_public_fn_over_budget",
            Self::NewDependency => "keel.surface.new_dependency_over_budget",
            Self::NewTest => "keel.surface.new_test_over_budget",
        }
    }
}

/// One charge against the write surface, with the line that caused it so a refusal can point.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Charge {
    pub debit: Debit,
    pub path: String,
    /// 1-based line number within the added side of the diff for that file.
    pub line: u32,
    pub symbol: String,
}

/// A rule the diff breaks. `rule` is a stable id; `detail` is for a human.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub rule: String,
    pub path: Option<String>,
    pub detail: String,
    /// Whether this finding refuses the diff. Count findings block only under
    /// `surfaceEnforcement: block`; objective contracts always do.
    pub blocking: bool,
}

/// The verdict on one diff under one policy version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Classification {
    pub policy_version: String,
    pub charges: Vec<Charge>,
    /// What the diff spent, per kind.
    pub totals: BTreeMap<Debit, u32>,
    /// What the diff was allowed to spend: a limit, not a charge.
    pub budget: SurfaceBudget,
    pub findings: Vec<Finding>,
    /// True when any BLOCKING finding exists. A refusal is a property of the findings, never a
    /// separate flag someone could set without one.
    pub refused: bool,
}

/// The rung a seat sits on. Each rung is a smaller write surface, not a smaller number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// May spend the full budget plus a declared allowance.
    Full,
    /// May edit inside existing files and types only: no new module, type or dependency.
    ContractOnly,
    /// May edit existing function bodies only: additionally no new public function or test.
    PatchOnly,
    /// May not write; may propose a plan for another seat.
    ProposeOnly,
}

impl Mode {
    /// The budget a mode leaves open. Independent of policy numbers on purpose: a rung is a
    /// shape, and the shapes are the paradigm, not a tunable.
    #[must_use]
    pub const fn cap(self, full: SurfaceBudget) -> SurfaceBudget {
        match self {
            Self::Full => full,
            Self::ContractOnly => SurfaceBudget {
                new_module: 0,
                new_type: 0,
                new_public_fn: full.new_public_fn,
                new_dependency: 0,
                new_test: full.new_test,
            },
            Self::PatchOnly | Self::ProposeOnly => SurfaceBudget {
                new_module: 0,
                new_type: 0,
                new_public_fn: 0,
                new_dependency: 0,
                new_test: 0,
            },
        }
    }
}

/// One node's outcome as the ladder sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeRecord {
    /// The watchdog refused or repaired this node's write.
    pub drifted: bool,
    /// The node's promise passed its named proof instrument.
    pub proven: bool,
}

/// Folds a seat's history into its mode. Newest record last. Only the last `window_nodes` count;
/// strikes never go below zero, so credit is never banked ahead of drift.
#[must_use]
pub fn ladder(history: &[NodeRecord], policy: &Ladder) -> Mode {
    let window = usize::try_from(policy.window_nodes).unwrap_or(usize::MAX);
    let start = history.len().saturating_sub(window);
    let mut strikes: u32 = 0;
    for record in &history[start..] {
        if record.drifted {
            strikes = strikes.saturating_add(1);
        }
        if record.proven {
            strikes = strikes.saturating_sub(policy.credit_per_proven_promise);
        }
    }
    if policy.strikes_per_rung == 0 {
        // A zero divisor is a policy that never demotes, not a panic. The schema forbids it;
        // this line is what makes the schema's promise hold even if the schema is bypassed.
        return Mode::Full;
    }
    match strikes / policy.strikes_per_rung {
        0 => Mode::Full,
        1 => Mode::ContractOnly,
        2 => Mode::PatchOnly,
        _ => Mode::ProposeOnly,
    }
}

/// The mode a seat actually writes in: the folded rung when the ladder is enabled, `Full` otherwise.
#[must_use]
pub fn effective_mode(history: &[NodeRecord], policy: &Ladder) -> Mode {
    if policy.enabled {
        ladder(history, policy)
    } else {
        Mode::Full
    }
}

/// Classifies a unified diff against the policy. `allowance` is what the promise declared at
/// planning time; it is capped by `policy.max_allowance` and added to the base budget, then the
/// whole is capped by `mode`.
#[must_use]
pub fn classify_write(
    diff: &str,
    policy: &KeelPolicy,
    allowance: Option<SurfaceBudget>,
    mode: Mode,
) -> Classification {
    let budget = mode.cap(
        policy.surface.plus(
            allowance
                .unwrap_or_default()
                .capped_by(policy.max_allowance),
        ),
    );
    let counts_block = policy.surface_enforcement == Enforcement::Block;
    let mut charges = Vec::new();
    let mut findings = Vec::new();
    let mut totals: BTreeMap<Debit, u32> = Debit::ALL.iter().map(|d| (*d, 0)).collect();
    let files = parse(diff);
    if files.is_empty() && !diff.trim().is_empty() && !only_renames_and_mode_changes(diff) {
        findings.push(Finding {
            rule: "keel.diff.unparseable".into(),
            path: None,
            detail: "no `+++ b/<path>` header found; nothing was classified".into(),
            blocking: true,
        });
    }
    for file in &files {
        if file.added.len() as u64 > u64::from(policy.body.max_file_lines_delta) {
            findings.push(Finding {
                rule: "keel.body.oversized_change".into(),
                blocking: counts_block,
                path: Some(file.path.clone()),
                detail: format!(
                    "{} added lines, limit {}",
                    file.added.len(),
                    policy.body.max_file_lines_delta
                ),
            });
        }
        let language = Language::of(&file.path);
        let test_file = is_test_path(&file.path);
        if file.is_new && language.is_some() && !test_file {
            charges.push(Charge {
                debit: Debit::NewModule,
                path: file.path.clone(),
                line: 0,
                symbol: file.path.clone(),
            });
        }
        if let Some(language) = language {
            for (index, line) in file.added.iter().enumerate() {
                let line_number = u32::try_from(index + 1).unwrap_or(u32::MAX);
                if let Some((debit, symbol)) = language.classify(line, test_file) {
                    charges.push(Charge {
                        debit,
                        path: file.path.clone(),
                        line: line_number,
                        symbol,
                    });
                }
            }
        } else if let Some(manifest) = Manifest::of(&file.path) {
            for (index, line) in file.added_with_context.iter().enumerate() {
                if let Some(symbol) = manifest.dependency(line, &file.added_with_context[..index]) {
                    charges.push(Charge {
                        debit: Debit::NewDependency,
                        path: file.path.clone(),
                        line: u32::try_from(index + 1).unwrap_or(u32::MAX),
                        symbol,
                    });
                }
            }
        }
    }
    for charge in &charges {
        *totals.entry(charge.debit).or_insert(0) += 1;
    }
    for debit in Debit::ALL {
        let charged = totals.get(&debit).copied().unwrap_or(0);
        let allowed = budget.get(debit);
        if charged > allowed {
            findings.push(Finding {
                rule: debit.over_budget_rule().into(),
                blocking: counts_block,
                path: None,
                detail: format!("charged {charged}, budget {allowed}"),
            });
        }
    }
    let refused = findings.iter().any(|finding| finding.blocking);
    Classification {
        policy_version: policy.version.clone(),
        charges,
        totals,
        budget,
        findings,
        refused,
    }
}

/// Checks a contract card's bounds: paths listed, not globbed; symbols listed; bytes bounded.
/// Returns the rule ids broken, empty when the card is within the policy.
#[must_use]
pub fn check_card(
    scope_paths: &[String],
    exported_symbols: &[String],
    card_bytes: u64,
    policy: &CardLimits,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    if scope_paths.is_empty() {
        findings.push(Finding {
            rule: "keel.card.scope_empty".into(),
            blocking: true,
            path: None,
            detail: "a card names at least one path".into(),
        });
    }
    if scope_paths.len() as u64 > u64::from(policy.max_scope_paths) {
        findings.push(Finding {
            rule: "keel.card.scope_too_wide".into(),
            blocking: false,
            path: None,
            detail: format!(
                "{} paths, limit {}",
                scope_paths.len(),
                policy.max_scope_paths
            ),
        });
    }
    for path in scope_paths {
        if path.contains(['*', '?', '[']) || path.contains("..") {
            findings.push(Finding {
                rule: "keel.card.scope_not_a_path".into(),
                blocking: true,
                path: Some(path.clone()),
                detail: "a scope is a list of paths; a glob is a description".into(),
            });
        }
    }
    if exported_symbols.len() as u64 > u64::from(policy.max_exported_symbols) {
        findings.push(Finding {
            rule: "keel.card.too_many_symbols".into(),
            blocking: false,
            path: None,
            detail: format!(
                "{} exported symbols, limit {}",
                exported_symbols.len(),
                policy.max_exported_symbols
            ),
        });
    }
    if card_bytes > u64::from(policy.max_card_bytes) {
        findings.push(Finding {
            rule: "keel.card.too_large".into(),
            blocking: false,
            path: None,
            detail: format!("{card_bytes} bytes, limit {}", policy.max_card_bytes),
        });
    }
    findings
}

/// Where the text the body rules read came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodySource {
    /// Given with `--body`: the caller says it is a pull request body.
    PullRequestBody,
    /// A markdown card file, which the machine cannot tell from a body.
    MarkdownCard,
}

/// `keel.card.identity_line_missing`: a pull request body must carry one filled
/// `Session: <name> [ref] · Head: <sha8>` line. Absent, or still a `<...>` template, blocks when the
/// text was given as a pull request body (`--body`); a markdown card file might not be a body, so
/// there it stays a warning.
#[must_use]
pub fn check_identity_line(body: &str, source: BodySource) -> Vec<Finding> {
    if body.lines().any(identity_line_is_filled) {
        return Vec::new();
    }
    vec![Finding {
        rule: "keel.card.identity_line_missing".into(),
        blocking: source == BodySource::PullRequestBody,
        path: Some("/card".into()),
        detail:
            "no filled `Session: <name> [ref] · Head: <sha8>` line; the identity line names the \
                 session that can be messaged and the head the body describes"
                .into(),
    }]
}

/// `keel.card.body_unread`: the card is a JSON file and no pull request body was given, so the
/// body rules (identity line, skills line, declared skills) did not run. Blocking, so a clean
/// result is never read as "the body is fine".
#[must_use]
pub fn body_unread() -> Vec<Finding> {
    vec![Finding {
        rule: "keel.card.body_unread".into(),
        blocking: true,
        path: Some("/card".into()),
        detail: "the pull request body was not read, so its identity-line and skills-line rules \
                 did not run; save the body to a file and pass it with `--body <file>`"
            .into(),
    }]
}

fn identity_line_is_filled(line: &str) -> bool {
    let line = line
        .trim()
        .trim_start_matches(['-', '*', '+', '>', ' ', '`'])
        .replace("**", "");
    let Some(rest) = line.strip_prefix("Session:") else {
        return false;
    };
    let Some((name, head)) = rest.split_once("Head:") else {
        return false;
    };
    let head = head.trim().trim_matches('`');
    let sha_len = head.chars().take_while(char::is_ascii_hexdigit).count();
    !name.contains(['<', '>']) && !name.replace('·', "").trim().is_empty() && sha_len >= 8
}

/// `keel.card.skills_line_missing`: a pull request body must carry a skills line, either
/// `Skills: <names>` or a `Skills usadas` / `Skills used` heading with a name under it. Absent, empty
/// or a `<...>` template is a warning, for the same reason as the identity line.
#[must_use]
pub fn check_skills_line(body: &str) -> Vec<Finding> {
    let body = body.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = body.lines().collect();
    if (0..lines.len()).any(|index| skills_line_is_filled(&lines, index)) {
        return Vec::new();
    }
    vec![Finding {
        rule: "keel.card.skills_line_missing".into(),
        blocking: false,
        path: Some("/card".into()),
        detail: "no filled `Skills: <the skills loaded, in order>` line (or `Skills usadas` \
                 heading with a name under it); the skills line is compared with the Skill calls \
                 the author made"
            .into(),
    }]
}

fn skills_line_is_filled(lines: &[&str], index: usize) -> bool {
    skills_line_text(lines, index).is_some()
}

/// The text a filled skills line carries after its heading: the same line, or the lines under a
/// bare heading up to the first blank, heading or `Key: value` line. `None` when `lines[index]` is
/// not a filled skills line.
fn skills_line_text(lines: &[&str], index: usize) -> Option<String> {
    let line = decorated_text(lines[index]);
    let lower = line.to_ascii_lowercase();
    // A template is a `<...>` pair; a lone `>` is an arrow between two skill names.
    let has_name = |text: &str| {
        let template = text
            .find('<')
            .is_some_and(|open| text[open..].contains('>'));
        !text.trim().is_empty() && !template
    };
    // The heading ends the line or is followed by `:`; `Skills used by authors` is prose.
    let rest = ["skills usadas", "skills used", "skills-used", "skills"]
        .into_iter()
        .find_map(|heading| {
            if !lower.starts_with(heading) {
                return None;
            }
            let after = line.get(heading.len()..)?.trim_start();
            let ends_heading = after.is_empty() || after.starts_with(':');
            let bare_skills = heading == "skills" && after.is_empty();
            (ends_heading && !bare_skills).then_some(after)
        })?;
    let same_line = rest.trim_start_matches(':').trim();
    if !same_line.is_empty() {
        return has_name(same_line).then(|| same_line.to_owned());
    }
    let names: Vec<String> = lines[index + 1..]
        .iter()
        .skip_while(|next| next.trim().is_empty())
        .take_while(|next| !next.trim().is_empty())
        .map(|next| (next.trim_start().starts_with('#'), decorated_text(next)))
        .take_while(|(heading, text)| {
            !heading && !is_key_line(text) && !is_not_used_label(text) && has_name(text)
        })
        .map(|(_, text)| text)
        .collect();
    (!names.is_empty()).then(|| names.join("\n"))
}

/// The skill names a pull request body's skills line declares, in order, without repeats.
/// `Skills: keel:keel, implement > keel-exec (via the Skill tool)` gives three names; a name is
/// what stands between separators (commas, semicolons, arrows, spaces), a parenthesised note is
/// dropped, and `none` style words declare nothing. Empty when the body has no filled skills line.
#[must_use]
pub fn declared_skills(body: &str) -> Vec<String> {
    let body = body.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = body.lines().collect();
    let Some(text) = (0..lines.len()).find_map(|index| skills_line_text(&lines, index)) else {
        return Vec::new();
    };
    let mut plain = String::new();
    let mut depth = 0_u32;
    for c in text.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            ',' | ';' | '>' | '→' | '*' | '`' | '"' | '\'' => plain.push(' '),
            _ => plain.push(c),
        }
    }
    // A sentence ends the names on its own line: what follows `. ` is prose. The next line of the
    // block is a new list item and is read on its own.
    let names_only = plain.lines().map(|line| &line[..sentence_end(line)]);
    let mut names: Vec<String> = Vec::new();
    for token in names_only.flat_map(str::split_whitespace) {
        let token = token.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        let is_name = token.starts_with(|c: char| c.is_ascii_alphanumeric())
            && token
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.'));
        let filler = ["none", "n", "nenhuma", "nenhum", "and", "e", "then", "-"];
        if is_name
            && !filler.contains(&token.to_ascii_lowercase().as_str())
            && !names.iter().any(|seen| seen == token)
        {
            names.push(token.to_owned());
        }
    }
    names
}

/// One `skill.loaded` record: the skill, who recorded it and where in the execution's order.
/// `session` and `agent` come from the record's evidence lines; either may be absent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillRecord {
    pub name: String,
    pub actor: String,
    pub session: Option<String>,
    pub agent: Option<String>,
    pub sequence: u64,
}

/// A `task.claimed` record: who claimed, where in the order, and the issue its description names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskClaim {
    pub actor: String,
    pub sequence: u64,
    pub issue: Option<u64>,
}

/// A `task.pr_opened` record: who opened, where in the order, and the head sha it names (full or
/// abbreviated).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrOpened {
    pub actor: String,
    pub sequence: u64,
    pub head_sha: String,
}

/// What an execution holds that the skills check reads: every `skill.loaded`, `task.claimed` and
/// `task.pr_opened` record, and every actor id that wrote any event.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkillHistory {
    pub records: Vec<SkillRecord>,
    pub claims: Vec<TaskClaim>,
    pub pr_opens: Vec<PrOpened>,
    pub actors: BTreeSet<String>,
}

/// What names the task under check, with no clock: the sha the range ends at and the issues the
/// pull request body closes.
#[derive(Clone, Copy, Debug, Default)]
pub struct TaskRef<'a> {
    pub head: Option<&'a str>,
    pub issues: &'a [u64],
}

/// The issue numbers a body closes: `Closes #N`, `Fixes #N`, `Resolves #N` and their other forms.
#[must_use]
pub fn closing_issues(body: &str) -> Vec<u64> {
    let mut found = Vec::new();
    for line in body.lines() {
        let lower = line.to_ascii_lowercase();
        for word in ["close", "fix", "resolve"] {
            let mut rest = lower.as_str();
            let mut seen = 0;
            while let Some(at) = rest.find(word) {
                // A keyword inside a longer word (`prefix #12`) closes nothing.
                let inside_word = lower[..seen + at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
                seen += at + word.len();
                rest = &rest[at + word.len()..];
                if inside_word {
                    continue;
                }
                let after = rest.trim_start_matches(|c: char| c.is_ascii_alphabetic());
                let after = after.strip_prefix(':').unwrap_or(after).trim_start();
                let digits: String = after
                    .strip_prefix('#')
                    .unwrap_or("")
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                if let Ok(number) = digits.parse::<u64>()
                    && !found.contains(&number)
                {
                    found.push(number);
                }
            }
        }
    }
    found
}

impl SkillRecord {
    fn made_by(&self, identity: &str) -> bool {
        self.actor == identity
            || self.session.as_deref() == Some(identity)
            || self.agent.as_deref() == Some(identity)
    }
}

/// The ref of the first filled identity line: the last `[...]` before `Head:`, so a session name
/// that holds parentheses or brackets of its own does not hide it. `None` when the line has none.
#[must_use]
pub fn identity_ref(body: &str) -> Option<String> {
    let line = body
        .trim_start_matches('\u{feff}')
        .lines()
        .find(|line| identity_line_is_filled(line))?;
    let before_head = line.split_once("Head:")?.0;
    let close = before_head.rfind(']')?;
    let open = before_head[..close].rfind('[')?;
    let found = before_head[open + 1..close].trim();
    (!found.is_empty()).then(|| found.to_owned())
}

/// Two shas name the same commit when one is a prefix of the other and both have 7 or more digits.
fn sha_names(recorded: &str, head: &str) -> bool {
    let (recorded, head) = (recorded.trim(), head.trim());
    recorded.len() >= 7
        && head.len() >= 7
        && (head.starts_with(recorded) || recorded.starts_with(head))
}

/// Where "this task" starts for an identity, as an execution sequence. The claim that opened the
/// task is the newest claim of the lane before the `task.pr_opened` that names the range head,
/// among the claims that name an issue the body closes (or no issue; every claim when the body
/// closes none); other pull requests the lane opened in between do not end the task; else
/// the lane's earliest claim of an issue the body closes; else, when the lane's claims name issues
/// and none is this one, nothing starts (no load counts); else its newest claim. Later claims
/// belong to later tasks and never move the start. A lane loads its skills just before it claims,
/// so the start reaches back to the first record of the session of the newest record before that
/// claim. With no claim, the start is the first record of the session of the lane's newest
/// `skill.loaded` record.
fn task_start(history: &SkillHistory, identity: &str, task: TaskRef<'_>) -> u64 {
    let own_claims: Vec<&TaskClaim> = history
        .claims
        .iter()
        .filter(|claim| claim.actor == identity)
        .collect();
    let newest = own_claims.iter().map(|claim| claim.sequence).max();
    let opened = task.head.and_then(|head| {
        history
            .pr_opens
            .iter()
            .filter(|open| open.actor == identity && sha_names(&open.head_sha, head))
            .map(|open| open.sequence)
            .max()
    });
    // A claim that names an issue the body does not close is another task's claim, even when it
    // is the newest one before the matching `task.pr_opened`.
    let by_pr = opened.and_then(|opened| {
        own_claims
            .iter()
            .filter(|claim| {
                task.issues.is_empty()
                    || claim.issue.is_none_or(|issue| task.issues.contains(&issue))
            })
            .map(|claim| claim.sequence)
            .filter(|sequence| *sequence < opened)
            .max()
    });
    let by_issue = own_claims
        .iter()
        .filter(|claim| {
            claim
                .issue
                .is_some_and(|issue| task.issues.contains(&issue))
        })
        .map(|claim| claim.sequence)
        .min();
    // Every claim of the lane names an issue, none of them this task's: the lane did not claim it
    // here. A claim with no issue could be this task's, so it falls back to the newest claim.
    let claimed_elsewhere = !task.issues.is_empty()
        && by_pr.is_none()
        && by_issue.is_none()
        && !own_claims.is_empty()
        && own_claims.iter().all(|claim| claim.issue.is_some());
    if claimed_elsewhere {
        return u64::MAX;
    }
    let claim = by_pr.or(by_issue).or(newest);
    // The loads before the claim belong to this task only back to the lane's previous claim of
    // another task: they were made for that one.
    let chosen_issue = claim.and_then(|claim| {
        own_claims
            .iter()
            .find(|c| c.sequence == claim)
            .and_then(|c| c.issue)
    });
    let previous = claim.and_then(|claim| {
        own_claims
            .iter()
            .filter(|c| c.sequence < claim && (chosen_issue.is_none() || c.issue != chosen_issue))
            .map(|c| c.sequence)
            .max()
    });
    let floor = previous.unwrap_or(0);
    let made: Vec<&SkillRecord> = history
        .records
        .iter()
        .filter(|record| record.made_by(identity))
        .collect();
    let last_before = made
        .iter()
        .filter(|record| {
            record.sequence >= floor && claim.is_none_or(|claim| record.sequence < claim)
        })
        .max_by_key(|record| record.sequence);
    let session_start = last_before.and_then(|last| {
        last.session.as_ref()?;
        made.iter()
            .filter(|record| record.session == last.session && record.sequence >= floor)
            .map(|record| record.sequence)
            .min()
    });
    match (claim, session_start) {
        (Some(claim), Some(start)) => claim.min(start),
        (Some(claim), None) => claim,
        (None, start) => start.unwrap_or(0),
    }
}

/// `keel.card.skill_not_loaded`: a declared skill the identity line's lane did not load for this
/// task. A record counts when the identity line's `ref` equals its actor, session or agent and it
/// is at or after `task_start`. A declared name matches a record's name when they are equal, or
/// when the declared name has no namespace and equals the record name's last segment (`keel` is
/// `keel:keel`). With no ref, or a ref no event of the execution carries, one
/// `keel.card.identity_ref_unknown` finding is returned and no per-skill finding, since the skills
/// cannot be attributed. `task` names the task with no clock (see `task_start`); no commit time
/// bounds anything, since a branch cut from or rebased onto a newer base is younger than its own
/// claim. Pure: the records are read by the caller.
#[must_use]
pub fn check_skills_loaded(
    declared: &[String],
    history: &SkillHistory,
    identity: Option<&str>,
    task: TaskRef<'_>,
) -> Vec<Finding> {
    let known = identity.filter(|id| {
        history.actors.contains(*id) || history.records.iter().any(|record| record.made_by(id))
    });
    let Some(identity) = known else {
        return vec![Finding {
            rule: "keel.card.identity_ref_unknown".into(),
            blocking: false,
            path: Some("/card/identity".into()),
            detail: "the identity line's `[ref]` is missing, or no record of the execution was \
                     made by it, so the skills line cannot be checked against its lane; write the \
                     ref of the session that loaded the skills"
                .into(),
        }];
    };
    let start = task_start(history, identity, task);
    let loaded: Vec<&str> = history
        .records
        .iter()
        .filter(|record| record.made_by(identity) && record.sequence >= start)
        .map(|record| record.name.as_str())
        .collect();
    declared
        .iter()
        .filter(|name| {
            !loaded.iter().any(|record| {
                *record == name.as_str()
                    || (!name.contains(':') && record.rsplit(':').next() == Some(name.as_str()))
            })
        })
        .map(|name| Finding {
            rule: "keel.card.skill_not_loaded".into(),
            blocking: false,
            path: Some(format!("/card/skills/{name}")),
            detail: format!(
                "the skills line names `{name}`, and the lane the identity line names has no \
                 `skill.loaded` record for it in this task; list only skills this session loaded \
                 through the Skill tool"
            ),
        })
        .collect()
}

/// `Advisor: not available`: a capitalised word or words, a colon, then a space. A plugin skill
/// name such as `keel:keel` has no space after its colon and is not one.
fn is_key_line(text: &str) -> bool {
    text.split_once(": ").is_some_and(|(key, _)| {
        key.starts_with(|c: char| c.is_ascii_uppercase())
            && key.chars().all(|c| c.is_ascii_alphabetic() || c == ' ')
    })
}

/// Where prose starts on a line: the first `.` followed by a space or tab that ends a word. A list
/// marker (`1. keel`) and an abbreviation (`e.g. keel`) are not sentence ends, so the names after
/// them are still read.
fn sentence_end(line: &str) -> usize {
    line.char_indices()
        .zip(line.chars().skip(1))
        .find_map(|((at, c), next)| {
            if c != '.' || !matches!(next, ' ' | '\t') {
                return None;
            }
            let word = line[..at]
                .trim_end()
                .rsplit(char::is_whitespace)
                .next()
                .unwrap_or("");
            let marker = !word.is_empty() && word.chars().all(|w| w.is_ascii_digit());
            (!marker && !word.contains('.')).then_some(at)
        })
        .unwrap_or(line.len())
}

/// `Não usadas nesta tarefa: ...`, `Not used: ...`, `Não carregadas: ...`: a label whose words
/// say the skills after it were not loaded. Such a line declares nothing and ends the list.
fn is_not_used_label(text: &str) -> bool {
    let Some((key, _)) = text.split_once(':') else {
        return false;
    };
    // A label is plain words before the colon; a list or a sentence with a colon later is not one.
    let plain_words = key.chars().all(|c| c.is_alphabetic() || c == ' ');
    plain_words
        && key.split_whitespace().any(|word| {
            matches!(
                word.to_lowercase().as_str(),
                "não" | "nao" | "not" | "unused" | "never" | "sem" | "without"
            )
        })
}

fn decorated_text(line: &str) -> String {
    line.trim()
        .trim_start_matches(['-', '*', '+', '>', '#', ' ', '`'])
        .replace("**", "")
}

/// A Keel contract card as `graphhelm keel check` reads it (#1330). The JSON shape is
/// `schemas/keel-card.schema.json` in the development-contracts package: the three-line card of
/// `docs/process/DELIVERY.md` (paths, promise, proving command) plus, for new public surface, the
/// symbols it adds and an optional allowance declared at planning time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Card {
    pub promise: String,
    /// Repository-relative paths, `/`-separated. A path names a file or a directory; a changed
    /// path is inside the card when it equals a scope path or lies under one.
    pub scope_paths: Vec<String>,
    /// The command that proves the promise.
    pub proof: String,
    #[serde(default)]
    pub exported_symbols: Vec<String>,
    #[serde(default)]
    pub allowance: Option<SurfaceBudget>,
    /// Journey contract ids whose screens prove the promise (spec §6.3). Advisory only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub journeys: Vec<String>,
    /// `false` with a reason waives the PreTool hook's test-first check (#3031). Not read here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_first: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_first_reason: Option<String>,
}

/// One path a diff touches, as read from its headers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedPath {
    pub path: String,
    pub is_new: bool,
    pub is_deleted: bool,
    /// False when the header carried a quoted or escaped path this reader does not decode. Such a
    /// path cannot be compared with a card plainly, so a scope finding on it is a signal only.
    pub plain: bool,
}

/// The write surface a diff spent, set beside what its card declared.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceReport {
    pub changed_files: u32,
    pub new_files: u32,
    pub new_test_files: u32,
    pub new_tests: u32,
    pub new_modules: u32,
    pub new_public_symbols: u32,
    pub new_dependencies: u32,
    pub card_scope_paths: Option<u32>,
    pub card_exported_symbols: Option<u32>,
    /// Public symbols the diff adds that the card does not name. Reported, not refused.
    pub undeclared_public_symbols: Vec<String>,
}

/// The whole verdict of `graphhelm keel check` on one diff, one optional card, one policy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeelCheck {
    pub policy_version: String,
    pub card_declared: bool,
    pub changed_paths: Vec<ChangedPath>,
    pub surface: SurfaceReport,
    pub classification: Classification,
    /// Card findings, scope findings and the classification's findings, in that order.
    pub findings: Vec<Finding>,
    /// True when any finding in `findings` is blocking.
    pub refused: bool,
    /// Every `keel-allow` excuse the line rules honoured. Absent when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exceptions: Vec<crate::keel_lines::HonouredException>,
}

impl KeelCheck {
    /// Adds the line rules' verdict: their findings block, and their honoured excuses are listed.
    pub fn add_lines(&mut self, lines: crate::keel_lines::LineReport) {
        self.findings.extend(lines.findings);
        self.exceptions.extend(lines.exceptions);
        self.refused = self.findings.iter().any(|finding| finding.blocking);
    }
}

/// Reads every path a unified diff touches from its headers: `diff --git`, `---`/`+++`, and
/// `rename from`/`rename to`. A binary or mode-only change has no `+++` line, so the `diff --git`
/// header is read too when its two sides are the same path. A quoted header path is kept as
/// written and marked not plain.
#[must_use]
pub fn changed_paths(diff: &str) -> Vec<ChangedPath> {
    let mut out: Vec<ChangedPath> = Vec::new();
    let mut new_file = false;
    let mut deleted_file = false;
    let mut block: Vec<String> = Vec::new();
    for raw in diff.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush_block(&mut block, new_file, deleted_file, &mut out);
            new_file = false;
            deleted_file = false;
            if let Some(path) = symmetric_header_path(rest) {
                block.push(path);
            } else if rest.starts_with('"') {
                block.push(rest.to_owned());
            }
            continue;
        }
        if line.starts_with("new file mode") {
            new_file = true;
        } else if line.starts_with("deleted file mode") {
            deleted_file = true;
        } else if let Some(path) = line
            .strip_prefix("rename from ")
            .or_else(|| line.strip_prefix("rename to "))
            .or_else(|| line.strip_prefix("copy to "))
        {
            push_unique(&mut block, path.to_owned());
        } else if let Some(side) = line
            .strip_prefix("+++ ")
            .or_else(|| line.strip_prefix("--- "))
        {
            let side = side.split('\t').next().unwrap_or(side);
            if side == "/dev/null" {
                continue;
            }
            let path = side
                .strip_prefix("a/")
                .or_else(|| side.strip_prefix("b/"))
                .unwrap_or(side);
            push_unique(&mut block, path.to_owned());
        }
    }
    flush_block(&mut block, new_file, deleted_file, &mut out);
    out
}

fn flush_block(
    block: &mut Vec<String>,
    is_new: bool,
    is_deleted: bool,
    out: &mut Vec<ChangedPath>,
) {
    for path in block.drain(..) {
        if let Some(existing) = out.iter_mut().find(|entry| entry.path == path) {
            existing.is_new |= is_new;
            existing.is_deleted |= is_deleted;
            continue;
        }
        let plain = !path.starts_with('"') && !path.contains('\\');
        out.push(ChangedPath {
            path,
            is_new,
            is_deleted,
            plain,
        });
    }
}

fn push_unique(block: &mut Vec<String>, path: String) {
    if !block.contains(&path) {
        block.push(path);
    }
}

/// Whether every line of `diff` belongs to a whole git block that renames a file unchanged, changes
/// its mode, or both: such a diff has no `+++` line, and `changed_paths` reads all it touches. A
/// half block, any other line, or a path that cannot be compared with a card answers false.
fn only_renames_and_mode_changes(diff: &str) -> bool {
    let comparable = |path: &str| {
        !path.starts_with('"')
            && !path.contains('\\')
            && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
    };
    let is_mode = |line: &str, side: &str| {
        line.strip_prefix(side)
            .is_some_and(|mode| mode.len() == 6 && mode.bytes().all(|b| b.is_ascii_digit()))
    };
    let lines: Vec<&str> = diff.lines().collect();
    let mut rest = lines.as_slice();
    while let Some((header, mut block)) = rest.split_first() {
        let Some(sides) = header.strip_prefix("diff --git ") else {
            return false;
        };
        let mut mode_changed = false;
        if let [old, new, after @ ..] = block
            && is_mode(old, "old mode ")
            && is_mode(new, "new mode ")
        {
            (mode_changed, block) = (true, after);
        }
        if let ["similarity index 100%", from, to, after @ ..] = block {
            let (Some(from), Some(to)) = (
                from.strip_prefix("rename from "),
                to.strip_prefix("rename to "),
            ) else {
                return false;
            };
            if !comparable(from) || !comparable(to) || sides != format!("a/{from} b/{to}") {
                return false;
            }
            block = after;
        } else if !mode_changed
            || !symmetric_header_path(sides).is_some_and(|path| comparable(&path))
        {
            return false;
        }
        rest = block;
    }
    true
}

/// `a/P b/P` -> `P`. Any other shape (a rename, a quoted path) returns `None`: the `---`/`+++` or
/// `rename` lines name those sides.
pub(crate) fn symmetric_header_path(rest: &str) -> Option<String> {
    let after = rest.strip_prefix("a/")?;
    let length = after.len().checked_sub(3)?;
    if length % 2 != 0 {
        return None;
    }
    let half = length / 2;
    let (left, right) = (after.get(..half)?, after.get(half..)?);
    (right.strip_prefix(" b/")? == left).then(|| left.to_owned())
}

fn normalize_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    let path = path.trim_start_matches("./");
    path.trim_end_matches('/').to_owned()
}

/// `keel.scope.path_outside_card`: every changed path must lie inside a scope path of the card.
/// Blocking when the path was read plainly; a quoted or escaped path is a signal, because this
/// reader cannot tell whether its decoded form is inside the card.
#[must_use]
pub fn check_scope(changed: &[ChangedPath], scope_paths: &[String]) -> Vec<Finding> {
    let scopes: Vec<String> = scope_paths
        .iter()
        .map(|scope| normalize_path(scope))
        .filter(|scope| !scope.is_empty())
        .collect();
    let mut findings = Vec::new();
    for entry in changed {
        let path = normalize_path(&entry.path);
        let inside = scopes.iter().any(|scope| {
            path == *scope
                || path
                    .strip_prefix(scope.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        });
        if inside {
            continue;
        }
        findings.push(Finding {
            rule: "keel.scope.path_outside_card".into(),
            path: Some(entry.path.clone()),
            detail: if entry.plain {
                format!(
                    "changed but not under any of the card's {} scope paths",
                    scopes.len()
                )
            } else {
                "quoted or escaped path not decoded; compare it with the card by hand".into()
            },
            blocking: entry.plain,
        });
    }
    findings
}

/// The entries of the guard file's `protectedPaths`, as the edit hook reads them: no key is an
/// empty list, and an entry that is not a text is skipped.
///
/// # Errors
///
/// The text is not a JSON object, or `protectedPaths` is not an array.
pub fn protected_paths(guard: &str) -> Result<Vec<String>, String> {
    let guard: serde_json::Value = serde_json::from_str(guard.trim_start_matches('\u{feff}'))
        .map_err(|error| error.to_string())?;
    let object = guard.as_object().ok_or("it is not a JSON object")?;
    let Some(listed) = object.get("protectedPaths") else {
        return Ok(Vec::new());
    };
    let listed = listed.as_array().ok_or("protectedPaths is not an array")?;
    Ok(listed
        .iter()
        .filter_map(serde_json::Value::as_str)
        .filter(|entry| !entry.is_empty())
        .map(str::to_owned)
        .collect())
}

/// An entry ending in `/` covers what is below it, and the path without the slash: a link or a
/// submodule at that place stands for the folder. ASCII case is ignored: on Windows two spellings
/// are one file.
fn is_protected(path: &str, protected: &[String]) -> bool {
    let path = path.as_bytes();
    protected.iter().any(|entry| {
        let entry = entry.as_bytes();
        match entry.strip_suffix(b"/") {
            Some(folder) => {
                path.eq_ignore_ascii_case(folder)
                    || path
                        .get(..entry.len())
                        .is_some_and(|below| below.eq_ignore_ascii_case(entry))
            }
            None => path.eq_ignore_ascii_case(entry),
        }
    })
}

/// The paths one entry may stand for. A quoted header is kept as written by `changed_paths`, so its
/// quoted parts are read here, escapes left as they are. A part is read as it stands and without an
/// `a/` or `b/` side: a `rename` line has none, so there such a folder is a real one.
pub(crate) fn spellings(path: &str) -> Vec<&str> {
    if !path.starts_with('"') {
        return vec![path];
    }
    let mut spellings = Vec::new();
    let (mut opened, mut escaped) = (None, false);
    for (at, character) in path.char_indices() {
        match (character, opened) {
            _ if escaped => escaped = false,
            ('\\', _) => escaped = true,
            ('"', None) => opened = Some(at + 1),
            ('"', Some(start)) => {
                let inner = &path[start..at];
                spellings.push(inner);
                spellings.extend(
                    inner
                        .strip_prefix("a/")
                        .or_else(|| inner.strip_prefix("b/")),
                );
                opened = None;
            }
            _ => {}
        }
    }
    spellings
}

/// `body` without its HTML comments, which the rendered page does not show. One that is never closed
/// hides the rest.
pub(crate) fn shown(body: &str) -> String {
    let mut shown = String::new();
    let mut rest = body;
    while let Some((before, comment)) = rest.split_once("<!--") {
        shown.push_str(before);
        rest = comment.split_once("-->").map_or("", |(_, after)| after);
    }
    shown.push_str(rest);
    shown
}

/// What a refusal adds when a comment left open is why the body does not show the line it asks for.
pub(crate) fn unclosed_comment_note(body: &str) -> &'static str {
    let open = body
        .rsplit_once("<!--")
        .is_some_and(|(_, after)| !after.contains("-->"));
    if open {
        " (the body opens an HTML comment that is never closed, which hides the rest of it)"
    } else {
        ""
    }
}

/// Whether `body` holds `path` as a whole path: no path character beside it, a sentence's full stop
/// aside.
fn names_path(body: &str, path: &str) -> bool {
    let in_path = |character: char| character.is_alphanumeric() || "_-.@/\\".contains(character);
    body.match_indices(path).any(|(at, _)| {
        let before = body[..at].chars().next_back();
        let after = body[at + path.len()..]
            .trim_start_matches('.')
            .chars()
            .next();
        !before.is_some_and(in_path) && !after.is_some_and(in_path)
    })
}

/// `keel.scope.protected_path_unnamed`: each changed file on the protected list whose exact path
/// the body does not hold outside an HTML comment. A rename counts both its paths.
#[must_use]
pub fn check_protected_named(
    changed: &[ChangedPath],
    protected: &[String],
    body: &str,
) -> Vec<Finding> {
    let (body, note) = (shown(body), unclosed_comment_note(body));
    let unnamed: BTreeSet<&str> = changed
        .iter()
        .flat_map(|entry| spellings(&entry.path))
        .filter(|path| is_protected(path, protected) && !names_path(&body, path))
        .collect();
    unnamed
        .into_iter()
        .map(|path| Finding {
            rule: "keel.scope.protected_path_unnamed".into(),
            path: Some(path.to_owned()),
            detail: format!(
                "it decides what passes: write `{path}` in the pull request body and say why it \
                 changes{note}"
            ),
            blocking: true,
        })
        .collect()
}

/// Runs the card bounds, the scope rule and the surface classifier over one diff. `card` carries
/// the card and its size in bytes. Without a card only the classifier runs, so no scope finding
/// exists and only an objective diff contract can block.
#[must_use]
pub fn check(diff: &str, card: Option<(&Card, u64)>, policy: &KeelPolicy) -> KeelCheck {
    let changed = changed_paths(diff);
    let classification = classify_write(
        diff,
        policy,
        card.and_then(|(card, _)| card.allowance),
        Mode::Full,
    );
    let mut findings = Vec::new();
    if let Some((card, bytes)) = card {
        findings.extend(check_card(
            &card.scope_paths,
            &card.exported_symbols,
            bytes,
            &policy.card,
        ));
        findings.extend(check_scope(&changed, &card.scope_paths));
    }
    findings.extend(classification.findings.iter().cloned());
    findings.extend(check_invariants(&changed, &policy.invariants));
    let count = |debit: Debit| classification.totals.get(&debit).copied().unwrap_or(0);
    let as_u32 = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let undeclared_public_symbols = card.map_or_else(Vec::new, |(card, _)| {
        classification
            .charges
            .iter()
            .filter(|charge| matches!(charge.debit, Debit::NewPublicFn | Debit::NewType))
            .filter(|charge| !card.exported_symbols.contains(&charge.symbol))
            .map(|charge| charge.symbol.clone())
            .collect()
    });
    let surface = SurfaceReport {
        changed_files: as_u32(changed.len()),
        new_files: as_u32(changed.iter().filter(|entry| entry.is_new).count()),
        new_test_files: as_u32(
            changed
                .iter()
                .filter(|entry| entry.is_new && is_test_path(&entry.path))
                .count(),
        ),
        new_tests: count(Debit::NewTest),
        new_modules: count(Debit::NewModule),
        new_public_symbols: count(Debit::NewPublicFn).saturating_add(count(Debit::NewType)),
        new_dependencies: count(Debit::NewDependency),
        card_scope_paths: card.map(|(card, _)| as_u32(card.scope_paths.len())),
        card_exported_symbols: card.map(|(card, _)| as_u32(card.exported_symbols.len())),
        undeclared_public_symbols,
    };
    let refused = findings.iter().any(|finding| finding.blocking);
    KeelCheck {
        policy_version: policy.version.clone(),
        card_declared: card.is_some(),
        changed_paths: changed,
        surface,
        classification,
        findings,
        refused,
        exceptions: Vec::new(),
    }
}

pub(crate) struct DiffFile {
    pub(crate) path: String,
    pub(crate) is_new: bool,
    /// Added lines only (without the leading `+`).
    pub(crate) added: Vec<String>,
    /// Added and context lines in order, with a leading marker `+` or ` ` so manifest section
    /// tracking can see headings that were not themselves added.
    pub(crate) added_with_context: Vec<String>,
    /// The `---` side: the name a deleted or renamed file had at the base.
    pub(crate) old_path: Option<String>,
    /// Removed lines, without the leading `-`.
    pub(crate) removed: Vec<String>,
}

#[cfg(test)]
thread_local! {
    /// #1259 observer: `parse` calls on this thread, read by a test before and after a call.
    pub(crate) static PARSE_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub(crate) fn parse(diff: &str) -> Vec<DiffFile> {
    #[cfg(test)]
    PARSE_CALLS.with(|calls| calls.set(calls.get() + 1));
    let mut files: Vec<DiffFile> = Vec::new();
    let mut pending_new = false;
    let mut in_hunk = false;
    let mut old_path = None;
    // The lines the open hunk still owes each side, `(old, new)`, as its `@@` header counts them.
    let mut left = (0_usize, 0_usize);
    let lines: Vec<&str> = diff
        .lines()
        .map(|raw| raw.strip_suffix('\r').unwrap_or(raw))
        .collect();
    for (index, &line) in lines.iter().enumerate() {
        if line.starts_with("diff --git ") {
            pending_new = false;
            in_hunk = false;
            continue;
        }
        if in_hunk && is_file_header(&lines[index..], left) {
            in_hunk = false;
        }
        if line.starts_with("new file mode") || !in_hunk && line == "--- /dev/null" {
            pending_new = true;
            continue;
        }
        if !in_hunk && let Some(path) = line.strip_prefix("+++ ") {
            let path = path.strip_prefix("b/").unwrap_or(path);
            let path = path.split('\t').next().unwrap_or(path).to_owned();
            files.push(DiffFile {
                path,
                is_new: pending_new,
                added: Vec::new(),
                added_with_context: Vec::new(),
                old_path: old_path.take(),
                removed: Vec::new(),
            });
            in_hunk = false;
            continue;
        }
        if !in_hunk && let Some(path) = line.strip_prefix("--- ") {
            let path = path.strip_prefix("a/").unwrap_or(path);
            old_path = path.split('\t').next().map(str::to_owned);
            continue;
        }
        if line.starts_with("@@") {
            in_hunk = true;
            left = hunk_counts(line);
            continue;
        }
        if !in_hunk {
            continue;
        }
        // A line past the counts is still read as content: a cut or edited hunk hides nothing.
        match line.chars().next() {
            Some('+') => left.1 = left.1.saturating_sub(1),
            Some('-') => left.0 = left.0.saturating_sub(1),
            Some(' ') | None => left = (left.0.saturating_sub(1), left.1.saturating_sub(1)),
            _ => {}
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if let Some(added) = line.strip_prefix('+') {
            file.added.push(added.to_owned());
            file.added_with_context.push(format!("+{added}"));
        } else if let Some(removed) = line.strip_prefix('-') {
            file.removed.push(removed.to_owned());
        } else if let Some(context) = line.strip_prefix(' ') {
            file.added_with_context.push(format!(" {context}"));
        } else if line.is_empty() {
            file.added_with_context.push(" ".into());
        }
    }
    files
}

/// The line counts of `@@ -a,b +c,d @@` as `(b, d)`; a missing count is 1.
fn hunk_counts(header: &str) -> (usize, usize) {
    let side = |mark: char| {
        header
            .split_whitespace()
            .find_map(|part| part.strip_prefix(mark))
            .map_or(0, |range| {
                range
                    .split_once(',')
                    .map_or(1, |(_, count)| count.parse().unwrap_or(0))
            })
    };
    (side('-'), side('+'))
}

/// Whether the lines at the head of `rest`, met inside a hunk, are the next file's headers: a
/// `---`, `+++`, `@@` run, unless the hunk's counts say the first two are its last two lines.
/// Every other `--- ` or `+++ ` inside a hunk is content.
fn is_file_header(rest: &[&str], left: (usize, usize)) -> bool {
    matches!(rest, [old, new, hunk, ..]
        if old.starts_with("--- ") && new.starts_with("+++ ") && hunk.starts_with("@@"))
        && left != (1, 1)
}

#[derive(Clone, Copy)]
enum Language {
    Rust,
    TypeScript,
    Python,
}

impl Language {
    fn of(path: &str) -> Option<Self> {
        let extension = path.rsplit('.').next()?;
        match extension {
            "rs" => Some(Self::Rust),
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Some(Self::TypeScript),
            "py" | "pyi" => Some(Self::Python),
            _ => None,
        }
    }

    /// One added line, one charge at most. Test declarations are charged even in test files;
    /// everything else in a test file is free, because a test file is not public surface.
    fn classify(self, line: &str, test_file: bool) -> Option<(Debit, String)> {
        let trimmed = line.trim_start();
        match self {
            Self::Rust => {
                if trimmed.starts_with("#[test]") || trimmed.starts_with("#[tokio::test") {
                    return Some((Debit::NewTest, "#[test]".into()));
                }
                if test_file {
                    return None;
                }
                let rest = trimmed.strip_prefix("pub ")?;
                if rest.starts_with('(') {
                    // pub(crate), pub(super): not public surface.
                    return None;
                }
                let rest = rest.strip_prefix("async ").unwrap_or(rest);
                let rest = rest.strip_prefix("unsafe ").unwrap_or(rest);
                let rest = rest.strip_prefix("const ").unwrap_or(rest);
                if let Some(name) = rest.strip_prefix("fn ") {
                    return Some((Debit::NewPublicFn, identifier(name)));
                }
                for keyword in ["struct ", "enum ", "trait ", "type ", "union "] {
                    if let Some(name) = rest.strip_prefix(keyword) {
                        return Some((Debit::NewType, identifier(name)));
                    }
                }
                None
            }
            Self::TypeScript => {
                if trimmed.starts_with("it(")
                    || trimmed.starts_with("it.each(")
                    || trimmed.starts_with("test(")
                    || trimmed.starts_with("test.each(")
                {
                    return Some((Debit::NewTest, first_string_literal(trimmed)));
                }
                if test_file {
                    return None;
                }
                let rest = trimmed.strip_prefix("export ")?;
                let rest = rest.strip_prefix("default ").unwrap_or(rest);
                let rest = rest.strip_prefix("declare ").unwrap_or(rest);
                let rest = rest.strip_prefix("abstract ").unwrap_or(rest);
                let rest = rest.strip_prefix("async ").unwrap_or(rest);
                if let Some(name) = rest.strip_prefix("function ") {
                    return Some((Debit::NewPublicFn, identifier(name.trim_start_matches('*'))));
                }
                for keyword in ["interface ", "type ", "class ", "enum "] {
                    if let Some(name) = rest.strip_prefix(keyword) {
                        return Some((Debit::NewType, identifier(name)));
                    }
                }
                for keyword in ["const ", "let ", "var "] {
                    if let Some(binding) = rest.strip_prefix(keyword) {
                        let name = identifier(binding);
                        let after = binding[name.len()..].trim_start();
                        let after = after.strip_prefix(':').map_or(after, |typed| {
                            typed
                                .split_once('=')
                                .map_or("", |(_, value)| value.trim_start())
                        });
                        let value = after.strip_prefix('=').map_or(after, str::trim_start);
                        let value = value.strip_prefix("async ").unwrap_or(value);
                        if value.starts_with('(') || value.starts_with("function") {
                            return Some((Debit::NewPublicFn, name));
                        }
                        return None;
                    }
                }
                None
            }
            Self::Python => {
                if let Some(name) = trimmed.strip_prefix("def test_") {
                    return Some((Debit::NewTest, format!("test_{}", identifier(name))));
                }
                if test_file || line.starts_with(char::is_whitespace) {
                    return None;
                }
                if let Some(name) = trimmed
                    .strip_prefix("def ")
                    .or_else(|| trimmed.strip_prefix("async def "))
                {
                    let name = identifier(name);
                    return (!name.starts_with('_')).then_some((Debit::NewPublicFn, name));
                }
                if let Some(name) = trimmed.strip_prefix("class ") {
                    let name = identifier(name);
                    return (!name.starts_with('_')).then_some((Debit::NewType, name));
                }
                None
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Manifest {
    Cargo,
    PackageJson,
    Requirements,
    PyProject,
}

impl Manifest {
    fn of(path: &str) -> Option<Self> {
        let name = path.rsplit('/').next()?;
        match name {
            "Cargo.toml" => Some(Self::Cargo),
            "package.json" => Some(Self::PackageJson),
            "pyproject.toml" => Some(Self::PyProject),
            _ if name.starts_with("requirements") && name.ends_with(".txt") => {
                Some(Self::Requirements)
            }
            _ => None,
        }
    }

    /// Whether `line` (with its `+`/` ` marker) adds a dependency, given the lines before it in
    /// the same file so the section heading — added or merely context — is known.
    fn dependency(self, line: &str, before: &[String]) -> Option<String> {
        let added = line.strip_prefix('+')?;
        let trimmed = added.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            return None;
        }
        match self {
            Self::Requirements => Some(identifier_loose(trimmed)),
            Self::Cargo | Self::PyProject => {
                if trimmed.starts_with('[') {
                    return None;
                }
                let section = before
                    .iter()
                    .rev()
                    .map(|entry| entry[1..].trim())
                    .find(|entry| entry.starts_with('['))
                    .unwrap_or("");
                let in_dependencies = match self {
                    Self::Cargo => section.contains("dependencies]"),
                    _ => {
                        section.starts_with("[tool.poetry.dependencies")
                            || section.starts_with("[tool.poetry.group")
                            || section.starts_with("[project.optional-dependencies")
                    }
                };
                if in_dependencies {
                    let (key, _) = trimmed.split_once('=')?;
                    return Some(key.trim().trim_matches('"').to_owned());
                }
                if matches!(self, Self::PyProject)
                    && section.starts_with("[project")
                    && trimmed.starts_with('"')
                    && before.iter().rev().any(|entry| {
                        let entry = entry[1..].trim();
                        entry.starts_with("dependencies")
                            || entry.starts_with("optional-dependencies")
                    })
                {
                    return Some(identifier_loose(trimmed.trim_matches(['"', ','])));
                }
                None
            }
            Self::PackageJson => {
                let mut depth = 0_i32;
                let mut in_dependencies = false;
                for entry in before {
                    let text = entry[1..].trim();
                    if depth == 1
                        && (text.starts_with("\"dependencies\"")
                            || text.starts_with("\"devDependencies\"")
                            || text.starts_with("\"peerDependencies\"")
                            || text.starts_with("\"optionalDependencies\""))
                    {
                        in_dependencies = true;
                    }
                    for character in text.chars() {
                        match character {
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth <= 1 {
                                    in_dependencies = false;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if in_dependencies && trimmed.starts_with('"') {
                    let name = trimmed.trim_start_matches('"');
                    let name = name.split('"').next()?;
                    return Some(name.to_owned());
                }
                None
            }
        }
    }
}

pub(crate) fn is_test_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    lower.contains("/tests/")
        || lower.contains("/test/")
        || lower.contains("/__tests__/")
        || lower.starts_with("tests/")
        || lower.starts_with("test/")
        || name.starts_with("test_")
        || name.ends_with("_test.py")
        || name.ends_with("_test.rs")
        || name.contains(".test.")
        || name.contains(".spec.")
}

fn identifier(text: &str) -> String {
    text.chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
        .collect()
}

fn identifier_loose(text: &str) -> String {
    text.chars()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '@' | '/'))
        .collect()
}

fn first_string_literal(text: &str) -> String {
    for quote in ['"', '\'', '`'] {
        if let Some((_, rest)) = text.split_once(quote)
            && let Some((literal, _)) = rest.split_once(quote)
        {
            return literal.to_owned();
        }
    }
    String::new()
}

/// Keel's prefix meaning (#328, #382): `a` and `b` touch when either equals, is under or contains
/// the other, compared on `/`-separated repository paths.
#[must_use]
pub fn paths_touch(a: &str, b: &str) -> bool {
    fn under(path: &str, root: &str) -> bool {
        let root = root.trim_end_matches('/');
        path == root || path.trim_end_matches('/') == root || path.starts_with(&format!("{root}/"))
    }
    under(a, b) || under(b, a)
}

/// Spec #382 §4, advisory: one `keel.invariant.<class>` warning per invariant class a changed
/// path touches, naming the first such path. For these classes a journey never replaces a test
/// that names the defect.
#[must_use]
pub fn check_invariants(
    changed: &[ChangedPath],
    invariants: &std::collections::BTreeMap<String, Vec<String>>,
) -> Vec<Finding> {
    invariants
        .iter()
        .filter_map(|(class, roots)| {
            let entry = changed
                .iter()
                .find(|entry| roots.iter().any(|root| paths_touch(&entry.path, root)))?;
            Some(Finding {
                rule: format!("keel.invariant.{class}"),
                path: Some(entry.path.clone()),
                detail: format!(
                    "invariant class `{class}`: a journey cannot observe this; the change needs a \
                     test that names the defect and fails on the parent (Law 3)"
                ),
                blocking: false,
            })
        })
        .collect()
}

/// One screen of a journey a card names, with whether its newest capture is fresh at the head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JourneyScreen {
    pub contract_id: String,
    pub step_id: String,
    pub scope_paths: Vec<String>,
    /// `None` when the newest capture is fresh at the head; otherwise why not, in words.
    pub not_fresh: Option<String>,
}

/// Spec §6.3, advisory: one `keel.journey.no_fresh_capture` warning per screen whose scope the
/// card's scope touches (a path equal to, under, or containing the other, Keel's prefix meaning)
/// and whose newest capture is not fresh. Never blocking.
#[must_use]
pub fn check_journeys(card_scope: &[String], screens: &[JourneyScreen]) -> Vec<Finding> {
    let touches = paths_touch;
    screens
        .iter()
        .filter_map(|screen| {
            let reason = screen.not_fresh.as_ref()?;
            let path = card_scope.iter().find(|card_path| {
                screen
                    .scope_paths
                    .iter()
                    .any(|screen_path| touches(card_path, screen_path))
            })?;
            Some(Finding {
                rule: "keel.journey.no_fresh_capture".to_owned(),
                path: Some(path.clone()),
                detail: format!("{}/{}: {reason}", screen.contract_id, screen.step_id),
                blocking: false,
            })
        })
        .collect()
}
