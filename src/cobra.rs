//! A faithful reimplementation of the `github.com/spf13/cobra` pieces skopeo
//! relies on: `Command`, `Traverse`, `Find`, `stripFlags`, `argsMinusFirstX`,
//! `legacyArgs`, `NoArgs`, `ExactArgs`, `SuggestionsFor`, `execute` order, and
//! help/usage rendering (`defaultUsageFunc`, `defaultHelpFunc`,
//! `defaultVersionFunc`, plus skopeo's `usageTemplate` + `adjustUsage`).

use crate::pflag::{rpad, trim_right_space, Flag, FlagSet};

/// `cobra.Args` rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgsRule {
    /// nil `Args`.
    Arbitrary,
    /// `cobra.NoArgs`.
    NoArgs,
    /// `cobra.ExactArgs(n)`.
    Exact(usize),
}

/// `minNamePadding`.
pub const MIN_NAME_PADDING: usize = 11;

/// A `cobra.Command`. Parent linkage is tracked externally by the caller.
#[derive(Clone, Debug)]
pub struct Command {
    pub use_line: String,
    pub short: String,
    pub long: String,
    pub example: String,
    pub hidden: bool,
    pub runnable: bool,
    pub args_rule: ArgsRule,
    /// skopeo `adjustUsage`: custom usage template + `DisableFlagsInUseLine`.
    pub adjusted_usage: bool,
    pub disable_flags_in_use_line: bool,
    pub local: FlagSet,
    pub persistent: FlagSet,
    pub subcommands: Vec<Command>,
}

impl Command {
    pub fn new(name: &str) -> Command {
        Command {
            use_line: name.to_string(),
            short: String::new(),
            long: String::new(),
            example: String::new(),
            hidden: false,
            runnable: true,
            args_rule: ArgsRule::Arbitrary,
            adjusted_usage: false,
            disable_flags_in_use_line: false,
            local: FlagSet::new(),
            persistent: FlagSet::new(),
            subcommands: Vec::new(),
        }
    }

    /// cobra `Name()`.
    pub fn name(&self) -> String {
        let u = self.use_line.trim();
        match u.find(' ') {
            Some(i) => u[..i].to_string(),
            None => u.to_string(),
        }
    }

    /// `HasAvailableSubCommands`.
    pub fn has_available_subcommands(&self) -> bool {
        self.subcommands.iter().any(|c| c.is_available_command())
    }

    pub fn has_subcommands(&self) -> bool {
        !self.subcommands.is_empty()
    }

    /// `IsAvailableCommand`.
    pub fn is_available_command(&self) -> bool {
        !self.hidden
    }

    pub fn has_example(&self) -> bool {
        !self.example.is_empty()
    }

    /// `NamePadding`.
    pub fn name_padding(&self) -> usize {
        self.subcommands
            .iter()
            .map(|c| c.name().len())
            .max()
            .unwrap_or(0)
            .max(MIN_NAME_PADDING)
    }

    /// `CommandPath()`.
    pub fn command_path(&self, parent_path: &str) -> String {
        let name = self.name();
        if parent_path.is_empty() {
            name
        } else {
            format!("{parent_path} {name}")
        }
    }

    /// `UseLine()`.
    pub fn use_line_for(&self, parent_path: &str, has_available_flags: bool) -> String {
        let name = self.name();
        let use_str = crate::pflag::replace_once(&self.use_line, &name, &name);
        let mut useline = if parent_path.is_empty() { use_str } else {
            format!("{parent_path} {use_str}")
        };
        if self.disable_flags_in_use_line || self.adjusted_usage {
            return useline;
        }
        if has_available_flags && !useline.contains("[flags]") {
            useline.push_str(" [flags]");
        }
        useline
    }

    /// `LocalFlags()`.
    pub fn local_flags(&self, parents_persistent: &[Flag]) -> Vec<Flag> {
        let mut out: Vec<Flag> = Vec::new();
        for f in self.local.flags().iter().chain(self.persistent.flags().iter()) {
            if out.iter().any(|x| x.name == f.name) {
                continue;
            }
            let is_parent_persistent = parents_persistent
                .iter()
                .any(|p| p.name == f.name && p.shorthand == f.shorthand && p.usage == f.usage);
            if is_parent_persistent {
                continue;
            }
            out.push(f.clone());
        }
        out
    }

    /// `InheritedFlags()`.
    pub fn inherited_flags(&self, parents_persistent: &[Flag]) -> Vec<Flag> {
        let local_names: Vec<String> = self
            .local
            .flags()
            .iter()
            .chain(self.persistent.flags().iter())
            .map(|f| f.name.clone())
            .collect();
        parents_persistent
            .iter()
            .filter(|f| !local_names.contains(&f.name))
            .cloned()
            .collect()
    }

    /// `HasAvailableLocalFlags`.
    pub fn has_available_local_flags(&self, parents_persistent: &[Flag]) -> bool {
        self.local_flags(parents_persistent).iter().any(|f| !f.hidden)
    }

    /// `HasAvailableInheritedFlags`.
    pub fn has_available_inherited_flags(&self, parents_persistent: &[Flag]) -> bool {
        self.inherited_flags(parents_persistent).iter().any(|f| !f.hidden)
    }

    /// `HasAvailableFlags`.
    pub fn has_available_flags(&self, parents_persistent: &[Flag]) -> bool {
        self.has_available_local_flags(parents_persistent) || self.has_available_inherited_flags(parents_persistent)
    }

    /// `mergePersistentFlags` → `c.Flags()`.
    pub fn merged_flags(&self, parents_persistent: &[Flag]) -> FlagSet {
        let mut set = FlagSet::new();
        set.add_flag_set(&self.local);
        set.add_flag_set(&self.persistent);
        for p in parents_persistent {
            if set.lookup(&p.name).is_none() {
                set.add(p.clone());
            }
        }
        set
    }
}

// ---------------------------------------------------------------------------
// Suggestions
// ---------------------------------------------------------------------------

/// `ld`.
pub fn levenshtein(s: &str, t: &str, ignore_case: bool) -> usize {
    let s = if ignore_case { s.to_lowercase() } else { s.to_string() };
    let t = if ignore_case { t.to_lowercase() } else { t.to_string() };
    let s: Vec<char> = s.chars().collect();
    let t: Vec<char> = t.chars().collect();
    let n = s.len();
    let m = t.len();
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for i in 0..=n {
        d[i][0] = i;
    }
    for j in 0..=m {
        d[0][j] = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = if s[i - 1] == t[j - 1] { 0 } else { 1 };
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
        }
    }
    d[n][m]
}

/// `SuggestionsFor`.
pub fn suggestions_for(cmd: &Command, typed_name: &str, min_distance: usize) -> Vec<String> {
    let mut suggestions = Vec::new();
    for c in &cmd.subcommands {
        if !c.is_available_command() {
            continue;
        }
        let levenshtein_distance = levenshtein(typed_name, &c.name(), true);
        let suggest_by_levenshtein = levenshtein_distance <= min_distance;
        let suggest_by_prefix = c.name().to_lowercase().starts_with(&typed_name.to_lowercase());
        if suggest_by_levenshtein || suggest_by_prefix {
            suggestions.push(c.name());
        }
    }
    suggestions
}

// ---------------------------------------------------------------------------
// stripFlags / argsMinusFirstX
// ---------------------------------------------------------------------------

/// `isFlagArg`.
#[allow(dead_code)]
fn is_flag_arg(arg: &str) -> bool {
    arg.starts_with('-') && arg.len() > 1
}

fn has_no_opt_def_val(name: &str, flags: &FlagSet) -> bool {
    flags
        .lookup(name)
        .and_then(|f| f.kind.no_opt_def_val())
        .map(|d| !d.is_empty())
        .unwrap_or(false)
}

fn short_has_no_opt_def_val(name: &str, flags: &FlagSet) -> bool {
    if name.is_empty() {
        return false;
    }
    let c = name.chars().next().unwrap();
    flags
        .shorthand_lookup(c)
        .and_then(|f| f.kind.no_opt_def_val())
        .map(|d| !d.is_empty())
        .unwrap_or(false)
}

/// `stripFlags`.
pub fn strip_flags(args: &[String], flags: &FlagSet) -> Vec<String> {
    if args.is_empty() {
        return Vec::new();
    }
    let mut commands: Vec<String> = Vec::new();
    let mut rest: Vec<String> = args.to_vec();

    while !rest.is_empty() {
        let s = rest.remove(0);
        if s == "--" {
            break;
        } else if s.starts_with("--") && !s.contains('=') && !has_no_opt_def_val(&s[2..], flags) {
            if rest.len() <= 1 {
                break;
            } else {
                rest.remove(0);
                continue;
            }
        } else if s.starts_with('-') && !s.contains('=') && s.len() == 2 && !short_has_no_opt_def_val(&s[1..], flags) {
            if rest.len() <= 1 {
                break;
            } else {
                rest.remove(0);
                continue;
            }
        } else if !s.is_empty() && !s.starts_with('-') {
            commands.push(s);
        }
    }
    commands
}

/// `argsMinusFirstX`.
pub fn args_minus_first_x(args: &[String], x: &str, flags: &FlagSet) -> Vec<String> {
    if args.is_empty() {
        return args.to_vec();
    }
    let mut i = 0;
    let mut check = true;
    while i < args.len() {
        let s = &args[i];
        if check {
            if s == "--" {
                check = false;
                i += 1;
                continue;
            }
            if s.starts_with("--") && !s.contains('=') && !has_no_opt_def_val(&s[2..], flags) {
                i += 2;
                continue;
            }
            if s.starts_with('-') && !s.contains('=') && s.len() == 2 && !short_has_no_opt_def_val(&s[1..], flags) {
                i += 2;
                continue;
            }
            if !s.starts_with('-') && s == x {
                let mut ret = args[..i].to_vec();
                ret.extend(args[i + 1..].iter().cloned());
                return ret;
            }
        }
        i += 1;
    }
    args.to_vec()
}

// ---------------------------------------------------------------------------
// Args validation
// ---------------------------------------------------------------------------

/// `legacyArgs`.
pub fn legacy_args(cmd: &Command, args: &[String], has_parent: bool) -> Result<(), String> {
    if !cmd.has_subcommands() {
        return Ok(());
    }
    if !has_parent && !args.is_empty() {
        let first = &args[0];
        let sugg = suggestions_for(cmd, first, 2);
        if sugg.is_empty() {
            return Err(format!("unknown command {} for {}", go_quote(first), go_quote(&cmd.command_path(""))));
        }
        let joined = sugg.join("\n\t");
        return Err(format!(
            "unknown command {} for {}\n\nDid you mean this?\n\t{joined}\n\n",
            go_quote(first),
            go_quote(&cmd.command_path(""))
        ));
    }
    Ok(())
}

/// `ValidateArgs`.
pub fn validate_args(cmd: &Command, args: &[String], _has_parent: bool) -> Result<(), String> {
    match cmd.args_rule {
        ArgsRule::Arbitrary => Ok(()), // `cobra.ArbitraryArgs`; `legacyArgs` is applied by `Find`, not `Traverse`
        ArgsRule::NoArgs => {
            if !args.is_empty() {
                return Err(format!("unknown command {} for {}", go_quote(&args[0]), go_quote(&cmd.command_path(""))));
            }
            Ok(())
        }
        ArgsRule::Exact(n) => {
            if args.len() != n {
                return Err(format!("accepts {} arg(s), received {}", n, args.len()));
            }
            Ok(())
        }
    }
}

fn go_quote(s: &str) -> String {
    crate::pflag::go_quote(s)
}

// ---------------------------------------------------------------------------
// Help / usage rendering
// ---------------------------------------------------------------------------

/// `defaultUsageFunc`.
pub fn render_default_usage(cmd: &Command, parent_path: &str, parents_persistent: &[Flag], _name_padding: usize) -> String {
    let mut out = String::from("Usage:");

    let local = cmd.local_flags(parents_persistent);
    let has_available_local_flags = local.iter().any(|f| !f.hidden);
    let has_available_flags = cmd.has_available_flags(parents_persistent);

    if cmd.runnable {
        out.push('\n');
        out.push_str("  ");
        out.push_str(&cmd.use_line_for(parent_path, has_available_flags));
    }
    if cmd.has_available_subcommands() {
        out.push_str("\n  ");
        out.push_str(&cmd.command_path(parent_path));
        out.push_str(" [command]");
    }
    if cmd.has_example() {
        out.push_str("\n\nExamples:\n");
        out.push_str(&cmd.example);
    }
    if cmd.has_available_subcommands() {
        out.push_str("\n\nAvailable Commands:");
        let name_padding = cmd.name_padding();
        let mut sorted: Vec<&Command> = cmd.subcommands.iter().collect();
        sorted.sort_by(|a, b| a.name().cmp(&b.name()));
        for sub in sorted {
            if sub.is_available_command() || sub.name() == "help" {
                out.push('\n');
                out.push_str("  ");
                out.push_str(&rpad(&sub.name(), name_padding));
                out.push(' ');
                out.push_str(&sub.short);
            }
        }
    }
    if has_available_local_flags {
        out.push_str("\n\nFlags:\n");
        out.push_str(&trim_right_space(&flag_usages_str(&local)));
    }
    if cmd.has_available_inherited_flags(parents_persistent) {
        out.push_str("\n\nGlobal Flags:\n");
        out.push_str(&trim_right_space(&flag_usages_str(&cmd.inherited_flags(parents_persistent))));
    }
    if cmd.has_available_subcommands() {
        out.push_str("\n\nUse \"");
        out.push_str(&cmd.command_path(parent_path));
        out.push_str(" [command] --help\" for more information about a command.");
    }
    out.push('\n');
    out
}

/// skopeo `usageTemplate` + `adjustUsage`.
pub fn render_skopeo_usage(cmd: &Command, parent_path: &str, parents_persistent: &[Flag], _name_padding: usize) -> String {
    let mut out = String::from("Usage:");

    let local = cmd.local_flags(parents_persistent);
    let has_available_local_flags = local.iter().any(|f| !f.hidden);
    let has_available_flags = cmd.has_available_flags(parents_persistent);

    if cmd.runnable {
        out.push('\n');
        out.push_str(&cmd.use_line_for(parent_path, has_available_flags));
    }
    if cmd.has_available_subcommands() {
        out.push_str("\n\n");
        out.push_str(&cmd.command_path(parent_path));
        out.push_str(" [command]");
    }
    if cmd.has_example() {
        out.push_str("\n\nExamples:\n");
        out.push_str(&cmd.example);
    }
    if cmd.has_available_subcommands() {
        out.push_str("\n\nAvailable Commands:");
        let name_padding = cmd.name_padding();
        let mut sorted: Vec<&Command> = cmd.subcommands.iter().collect();
        sorted.sort_by(|a, b| a.name().cmp(&b.name()));
        for sub in sorted {
            if sub.is_available_command() || sub.name() == "help" {
                out.push('\n');
                out.push_str(&rpad(&sub.name(), name_padding));
                out.push(' ');
                out.push_str(&sub.short);
            }
        }
    }
    if has_available_local_flags {
        out.push_str("\n\nFlags:\n");
        out.push_str(&trim_right_space(&flag_usages_str(&local)));
    }
    // `{{if .HasAvailableInheritedFlags}}\n{{end}}`
    if cmd.has_available_inherited_flags(parents_persistent) {
        out.push('\n');
    }
    out.push('\n');
    out
}

fn flag_usages_str(flags: &[Flag]) -> String {
    let mut set = FlagSet::new();
    for f in flags {
        set.add(f.clone());
    }
    set.flag_usages()
}

/// `UsageString`.
pub fn usage_string(cmd: &Command, parent_path: &str, parents_persistent: &[Flag], name_padding: usize) -> String {
    if cmd.adjusted_usage {
        render_skopeo_usage(cmd, parent_path, parents_persistent, name_padding)
    } else {
        render_default_usage(cmd, parent_path, parents_persistent, name_padding)
    }
}

/// `defaultHelpFunc`.
pub fn render_help(cmd: &Command, parent_path: &str, parents_persistent: &[Flag], name_padding: usize) -> String {
    let mut usage_text = if !cmd.long.is_empty() {
        cmd.long.clone()
    } else {
        cmd.short.clone()
    };
    usage_text = trim_right_space(&usage_text);

    let mut out = String::new();
    if !usage_text.is_empty() {
        out.push_str(&usage_text);
        out.push('\n');
        out.push('\n');
    }
    if cmd.runnable || cmd.has_subcommands() {
        out.push_str(&usage_string(cmd, parent_path, parents_persistent, name_padding));
    }
    out
}

/// `defaultVersionFunc`.
pub fn render_version(name: &str, version: &str) -> String {
    format!("{name} version {version}\n")
}
