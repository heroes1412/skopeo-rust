//! A faithful reimplementation of the `github.com/spf13/pflag` pieces skopeo
//! (and cobra) rely on: exact `Set` semantics, `parseArgs` / `parseLongArg` /
//! `parseShortArg` / `parseSingleShortArg`, `Set`, exact error strings, and
//! `FlagUsagesWrapped(0)` rendering including `UnquoteUsage`.
//!
//! Semantics mirror pflag v1.x as vendored in skopeo v1.25.2.

use std::fmt;

// ---------------------------------------------------------------------------
// Value kinds
// ---------------------------------------------------------------------------

/// Which pflag `Value` implementation backs a flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `flag.BoolVarP`: `NoOptDefVal = "true"`, type `bool`.
    Bool,
    /// `commonFlag.OptionalBoolFlag`: type `bool`, `NoOptDefVal = "true"`.
    OptionalBool,
    /// `flag.StringVarP`: type `string`.
    String,
    /// `commonFlag.NewOptionalStringValue`: type `string`.
    OptionalString,
    /// `flag.IntVarP`: type `int`, `strconv.ParseInt(s, 0, 64)`.
    Int,
    /// `commonFlag.NewOptionalIntValue`: type `int`, `strconv.ParseInt(s, 0, 64)`.
    OptionalInt,
    /// `flag.UintVarP`: type `uint`, `strconv.ParseUint(s, 0, 64)`.
    Uint,
    /// `flag.DurationVarP`: type `duration`, `time.ParseDuration`.
    Duration,
    /// `flag.StringSliceVarP`: type `stringSlice`, comma separated + CSV.
    StringSlice,
    /// `flag.IntSliceVarP`: type `intSlice`, comma separated `strconv.Atoi`.
    IntSlice,
    /// `algorithmValue` (`inspect --manifest-digest`): type `algorithm`.
    Algorithm,
}

impl Kind {
    /// pflag `Value.Type()`.
    pub fn type_name(self) -> &'static str {
        match self {
            Kind::Bool | Kind::OptionalBool => "bool",
            Kind::String | Kind::OptionalString => "string",
            Kind::Int | Kind::OptionalInt => "int",
            Kind::Uint => "uint",
            Kind::Duration => "duration",
            Kind::StringSlice => "stringSlice",
            Kind::IntSlice => "intSlice",
            Kind::Algorithm => "algorithm",
        }
    }

    /// pflag `Flag.NoOptDefVal`.
    pub fn no_opt_def_val(self) -> Option<&'static str> {
        match self {
            Kind::Bool | Kind::OptionalBool => Some("true"),
            _ => None,
        }
    }

    /// Whether `Value.Type() == "bool"`.
    pub fn is_bool(self) -> bool {
        matches!(self, Kind::Bool | Kind::OptionalBool)
    }
}

/// A parsed flag value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Bool(bool),
    Str(String),
    Int(i64),
    Uint(u64),
    /// Nanoseconds, like Go `time.Duration`.
    Duration(i64),
    StrList(Vec<String>),
    IntList(Vec<i64>),
}

// ---------------------------------------------------------------------------
// Flag definition
// ---------------------------------------------------------------------------

/// A `pflag.Flag`.
#[derive(Clone, Debug)]
pub struct Flag {
    pub name: String,
    pub shorthand: Option<char>,
    pub kind: Kind,
    pub usage: String,
    pub hidden: bool,
    /// pflag `Flag.DefValue` (string form of the default).
    pub def_value: String,
    /// Current value.
    pub value: Value,
    /// Whether the flag was explicitly set (`Present()`/`Changed`).
    pub changed: bool,
    /// For string-slice flags: has `Set` been called at least once.
    list_changed: bool,
}

impl Flag {
    pub fn new(name: &str, kind: Kind, usage: &str) -> Flag {
        Flag {
            name: name.to_string(),
            shorthand: None,
            kind,
            usage: usage.to_string(),
            hidden: false,
            def_value: default_def_value(kind),
            value: default_value(kind),
            changed: false,
            list_changed: false,
        }
    }

    pub fn shorthand(mut self, c: char) -> Flag {
        self.shorthand = Some(c);
        self
    }

    pub fn hidden(mut self, hidden: bool) -> Flag {
        self.hidden = hidden;
        self
    }

    pub fn default_value_string(mut self, def: &str) -> Flag {
        // pflag records DefValue as given and resets Value to it.
        self.def_value = def.to_string();
        self.value = parse_default(self.kind, def);
        self
    }

    /// Reset to the default, clear `changed` (used between parses).
    pub fn reset(&mut self) {
        self.changed = false;
        self.list_changed = false;
        self.value = parse_default(self.kind, &self.def_value);
    }

    // ---- typed accessors -------------------------------------------------

    pub fn bool_value(&self) -> bool {
        match self.value {
            Value::Bool(b) => b,
            _ => false,
        }
    }

    /// pflag `Present()`: flag was explicitly set.
    pub fn present(&self) -> bool {
        self.changed
    }

    pub fn string_value(&self) -> &str {
        match &self.value {
            Value::Str(s) => s,
            _ => "",
        }
    }

    pub fn int_value(&self) -> i64 {
        match self.value {
            Value::Int(i) => i,
            _ => 0,
        }
    }

    pub fn uint_value(&self) -> u64 {
        match self.value {
            Value::Uint(u) => u,
            _ => 0,
        }
    }

    pub fn duration_value(&self) -> i64 {
        match self.value {
            Value::Duration(d) => d,
            _ => 0,
        }
    }

    pub fn string_list(&self) -> &[String] {
        match &self.value {
            Value::StrList(l) => l,
            _ => &[],
        }
    }

    pub fn int_list(&self) -> &[i64] {
        match &self.value {
            Value::IntList(l) => l,
            _ => &[],
        }
    }

    /// `OptionalBool` read: `Some(value)` when present.
    pub fn optional_bool(&self) -> Option<bool> {
        if self.changed {
            Some(self.bool_value())
        } else {
            None
        }
    }

    /// `OptionalString` read: `Some(value)` when present.
    pub fn optional_string(&self) -> Option<&str> {
        if self.changed {
            Some(self.string_value())
        } else {
            None
        }
    }

    /// `OptionalInt` read: `Some(value)` when present.
    pub fn optional_int(&self) -> Option<i64> {
        if self.changed {
            Some(self.int_value())
        } else {
            None
        }
    }

    /// `UnquoteUsage(flag)`.
    pub fn unquote_usage(&self) -> (String, String) {
        unquote_usage(&self.usage, self.kind.type_name())
    }
}

fn default_def_value(kind: Kind) -> String {
    match kind {
        Kind::Bool | Kind::OptionalBool => "false".to_string(),
        Kind::String | Kind::OptionalString | Kind::Algorithm => String::new(),
        Kind::Int | Kind::OptionalInt | Kind::Uint => "0".to_string(),
        Kind::Duration => "0s".to_string(),
        Kind::StringSlice | Kind::IntSlice => "[]".to_string(),
    }
}

fn default_value(kind: Kind) -> Value {
    match kind {
        Kind::Bool | Kind::OptionalBool => Value::Bool(false),
        Kind::String | Kind::OptionalString | Kind::Algorithm => Value::Str(String::new()),
        Kind::Int | Kind::OptionalInt => Value::Int(0),
        Kind::Uint => Value::Uint(0),
        Kind::Duration => Value::Duration(0),
        Kind::StringSlice => Value::StrList(Vec::new()),
        Kind::IntSlice => Value::IntList(Vec::new()),
    }
}

/// Parse a default string the way `pflag` would (`Set` at registration).
fn parse_default(kind: Kind, def: &str) -> Value {
    if def.is_empty() {
        return default_value(kind);
    }
    match kind {
        Kind::Bool | Kind::OptionalBool => Value::Bool(parse_bool(def).unwrap_or(false)),
        Kind::String | Kind::OptionalString | Kind::Algorithm => Value::Str(def.to_string()),
        Kind::Int | Kind::OptionalInt => Value::Int(parse_int_base0(def).unwrap_or(0)),
        Kind::Uint => Value::Uint(parse_uint_base0(def).unwrap_or(0)),
        Kind::Duration => Value::Duration(parse_duration(def).unwrap_or(0)),
        Kind::StringSlice => Value::StrList(read_as_csv(def).unwrap_or_default()),
        Kind::IntSlice => Value::IntList(parse_int_slice(def).unwrap_or_default()),
    }
}

/// pflag `UnquoteUsage`.
pub fn unquote_usage(usage: &str, type_name: &str) -> (String, String) {
    // Look for a back-quoted name, but avoid the strings package.
    let bytes = usage.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let mut j = i + 1;
            while j < bytes.len() {
                if bytes[j] == b'`' {
                    let name = &usage[i + 1..j];
                    let rendered = format!("{}{}{}", &usage[..i], name, &usage[j + 1..]);
                    return (name.to_string(), rendered);
                }
                j += 1;
            }
            break; // Only one back quote; use type name.
        }
        i += 1;
    }

    let mut name = type_name.to_string();
    match name.as_str() {
        "bool" | "boolfunc" => name = String::new(),
        "func" => name = "value".to_string(),
        "float64" => name = "float".to_string(),
        "int64" => name = "int".to_string(),
        "uint64" => name = "uint".to_string(),
        "stringSlice" => name = "strings".to_string(),
        "intSlice" => name = "ints".to_string(),
        "uintSlice" => name = "uints".to_string(),
        "boolSlice" => name = "bools".to_string(),
        _ => {}
    }
    (name, usage.to_string())
}

// ---------------------------------------------------------------------------
// FlagSet
// ---------------------------------------------------------------------------

/// An ordered `pflag.FlagSet`.
#[derive(Clone, Debug, Default)]
pub struct FlagSet {
    flags: Vec<Flag>,
    /// Whether to sort flags lexicographically when rendering usage (pflag `SortFlags`, default true).
    pub sort_flags: bool,
    /// Whether parsing allows interspersed positional args (pflag `interspersed`, default true).
    pub interspersed: bool,
}

impl FlagSet {
    pub fn new() -> FlagSet {
        FlagSet {
            flags: Vec::new(),
            sort_flags: true,
            interspersed: true,
        }
    }

    pub fn add(&mut self, flag: Flag) -> &mut Flag {
        let idx = self.flags.len();
        self.flags.push(flag);
        &mut self.flags[idx]
    }

    pub fn add_flag_set(&mut self, other: &FlagSet) {
        for flag in &other.flags {
            if self.lookup(&flag.name).is_none() {
                self.flags.push(flag.clone());
            }
        }
    }

    pub fn lookup(&self, name: &str) -> Option<&Flag> {
        self.flags.iter().find(|f| f.name == name)
    }

    pub fn lookup_mut(&mut self, name: &str) -> Option<&mut Flag> {
        self.flags.iter_mut().find(|f| f.name == name)
    }

    pub fn get_flag(&self, name: &str) -> bool {
        self.lookup(name).map(|f| f.bool_value()).unwrap_or(false)
    }

    pub fn string_opt(&self, name: &str) -> Option<&str> {
        // pflag `StringVar` always has a value; clap-like `get_one::<String>` returns Some when present.
        match self.lookup(name) {
            Some(f) => {
                if f.changed || matches!(f.kind, Kind::String | Kind::Algorithm) {
                    Some(f.string_value())
                } else {
                    f.optional_string()
                }
            }
            None => None,
        }
    }

    pub fn string_list_named(&self, name: &str) -> &[String] {
        self.lookup(name).map(|f| f.string_list()).unwrap_or(&[])
    }

    pub fn int_list_named(&self, name: &str) -> &[i64] {
        self.lookup(name).map(|f| f.int_list()).unwrap_or(&[])
    }

    pub fn opt_int(&self, name: &str) -> Option<i64> {
        self.lookup(name).and_then(|f| f.optional_int())
    }

    pub fn opt_bool(&self, name: &str) -> Option<bool> {
        self.lookup(name).and_then(|f| f.optional_bool())
    }
    pub fn shorthand_lookup(&self, c: char) -> Option<&Flag> {
        self.flags.iter().find(|f| f.shorthand == Some(c))
    }

    pub fn len(&self) -> usize {
        self.flags.len()
    }

    pub fn is_empty(&self) -> bool {
        self.flags.is_empty()
    }

    /// All flags in registration order.
    pub fn flags(&self) -> &[Flag] {
        &self.flags
    }

    /// Flags sorted lexicographically by name (`VisitAll` with `SortFlags`).
    pub fn sorted(&self) -> Vec<&Flag> {
        let mut v: Vec<&Flag> = self.flags.iter().collect();
        if self.sort_flags {
            v.sort_by(|a, b| a.name.cmp(&b.name));
        }
        v
    }

    pub fn reset_all(&mut self) {
        for f in &mut self.flags {
            f.reset();
        }
    }

    /// pflag `FlagSet.Set`.
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), SetError> {
        let flag = match self.flags.iter_mut().find(|f| f.name == name) {
            Some(f) => f,
            None => return Err(SetError::no_such_flag(name)),
        };
        set_flag_value(flag, value).map_err(SetError::new)?;
        flag.changed = true;
        Ok(())
    }

    /// pflag `FlagSet.Parse`. Positional args are returned.
    pub fn parse(&mut self, args: &[String]) -> Result<Vec<String>, String> {
        let mut positionals: Vec<String> = Vec::new();
        let mut rest: Vec<String> = args.to_vec();

        while let Some(s) = rest.first().cloned() {
            rest.remove(0);
            if s.is_empty() || !s.starts_with('-') || s == "-" {
                if !self.interspersed {
                    positionals.push(s);
                    positionals.extend(rest);
                    return Ok(positionals);
                }
                positionals.push(s);
                continue;
            }

            if s.starts_with("--") {
                if s == "--" {
                    // "--" terminates the flags
                    positionals.extend(rest);
                    return Ok(positionals);
                }
                rest = self.parse_long_arg(&s, rest)?;
            } else {
                rest = self.parse_short_arg(&s, rest)?;
            }
        }
        Ok(positionals)
    }

    /// `parseLongArg`.
    fn parse_long_arg(&mut self, s: &str, rest: Vec<String>) -> Result<Vec<String>, String> {
        let mut rest = rest;
        let name_part = &s[2..];
        if name_part.is_empty() || name_part.starts_with('-') || name_part.starts_with('=') {
            return Err(format!("bad flag syntax: {s}"));
        }

        let (name, inline_value) = match name_part.find('=') {
            Some(eq) => (&name_part[..eq], Some(name_part[eq + 1..].to_string())),
            None => (name_part, None),
        };

        if self.lookup(name).is_none() {
            // pflag special case: undefined `help`.
            if name == "help" {
                return Err(ErrHelp::MESSAGE.to_string());
            }
            return Err(format!("unknown flag: --{name}"));
        }

        let value = if let Some(v) = inline_value {
            // '--flag=arg'
            v
        } else if self
            .lookup(name)
            .and_then(|f| f.kind.no_opt_def_val())
            .map(|d| !d.is_empty())
            .unwrap_or(false)
        {
            // '--flag' (arg was optional)
            self.lookup(name).unwrap().kind.no_opt_def_val().unwrap().to_string()
        } else if let Some(first) = rest.first().cloned() {
            // '--flag arg'
            rest.remove(0);
            first
        } else {
            // '--flag' (arg was required)
            return Err(format!("flag needs an argument: --{name}"));
        };

        let flag_name = name.to_string();
        let flag = self.flags.iter_mut().find(|f| f.name == flag_name).unwrap();
        set_flag_value(flag, &value)?;
        flag.changed = true;
        Ok(rest)
    }

    /// `parseShortArg` + `parseSingleShortArg`.
    fn parse_short_arg(&mut self, s: &str, rest: Vec<String>) -> Result<Vec<String>, String> {
        let original_args = rest;
        let mut out_args = original_args.clone();
        let mut shorthands: Vec<u8> = s[1..].as_bytes().to_vec();

        while !shorthands.is_empty() {
            // `shorthands` as a Go string (remaining, starting with current byte).
            let shorthands_str = String::from_utf8_lossy(&shorthands).to_string();
            let c_byte = shorthands[0];
            let c = c_byte as char;

            let flag_idx = match self.flags.iter().position(|f| f.shorthand == Some(c)) {
                Some(idx) => idx,
                None => {
                    if c_byte == b'h' {
                        return Err(ErrHelp::MESSAGE.to_string());
                    }
                    return Err(format!("unknown shorthand flag: '{c}' in -{shorthands_str}"));
                }
            };

            // pflag computes `outShorts` and `outArgs`.
            let out_shorts: Vec<u8>;
            let value: String;

            let no_opt_def = self.flags[flag_idx].kind.no_opt_def_val().filter(|d| !d.is_empty());

            if shorthands.len() > 2 && shorthands[1] == b'=' {
                // '-f=arg'
                value = String::from_utf8_lossy(&shorthands[2..]).to_string();
                out_shorts = Vec::new();
            } else if no_opt_def.is_some() {
                // '-f' (arg was optional)
                value = no_opt_def.unwrap().to_string();
                out_shorts = shorthands[1..].to_vec();
            } else if shorthands.len() > 1 {
                // '-farg'
                value = String::from_utf8_lossy(&shorthands[1..]).to_string();
                out_shorts = Vec::new();
            } else if !original_args.is_empty() {
                // '-f arg'
                value = original_args[0].clone();
                out_args = original_args[1..].to_vec();
                out_shorts = shorthands[1..].to_vec();
            } else {
                // '-f' (arg was required)
                return Err(format!("flag needs an argument: '{c}' in -{shorthands_str}"));
            }

            let flag = &mut self.flags[flag_idx];
            set_flag_value(flag, &value)?;
            flag.changed = true;

            shorthands = out_shorts;
        }

        Ok(out_args)
    }

    // ---- rendering -------------------------------------------------------

    /// `FlagUsagesWrapped(0)`.
    pub fn flag_usages(&self) -> String {
        let mut lines: Vec<(String, String)> = Vec::new();
        let mut maxlen = 0usize;

        for flag in self.sorted() {
            if flag.hidden {
                continue;
            }
            let mut line = String::new();
            if let Some(shorthand) = flag.shorthand {
                line.push_str(&format!("  -{shorthand}, --{}", flag.name));
            } else {
                line.push_str(&format!("      --{}", flag.name));
            }

            let (varname, usage) = flag.unquote_usage();
            if !varname.is_empty() {
                line.push(' ');
                line.push_str(&varname);
            }
            if let Some(no_opt) = flag.kind.no_opt_def_val() {
                // pflag checks `flag.NoOptDefVal != ""`.
                if !no_opt.is_empty() {
                    match flag.kind.type_name() {
                        "string" => line.push_str(&format!("[=\"{no_opt}\"]")),
                        "bool" | "boolfunc" => {
                            if no_opt != "true" {
                                line.push_str(&format!("[={no_opt}]"));
                            }
                        }
                        _ => line.push_str(&format!("[={no_opt}]")),
                    }
                }
            }

            // The flag usage (with `(default ...)`).
            let mut desc = usage;
            if !default_is_zero_value(flag) {
                if flag.kind.type_name() == "string" {
                    desc.push_str(&format!(" (default {})", go_quote(&flag.def_value)));
                } else {
                    desc.push_str(&format!(" (default {})", flag.def_value));
                }
            }

            let prefix_len = line.len(); // `line` ends just before \x00
            maxlen = maxlen.max(prefix_len + 1); // +1 for \x00
            lines.push((line, desc));
        }

        let mut out = String::new();
        for (prefix, desc) in lines {
            let spacing = maxlen - prefix.len();
            // fmt.Fprintln(buf, line[:sidx], spacing, wrapped)
            out.push_str(&prefix);
            out.push(' ');
            for _ in 0..spacing {
                out.push(' ');
            }
            out.push(' ');
            out.push_str(&desc);
            out.push('\n');
        }
        out
    }
}

/// `ErrHelp`.
pub struct ErrHelp;

impl ErrHelp {
    pub const MESSAGE: &'static str = "pflag: help requested";
}

/// `pflag.InvalidValueError`'s cause, without the wrapping.
#[derive(Debug, Clone)]
pub struct SetError {
    message: String,
}

impl SetError { pub fn new(message: String) -> SetError { SetError { message } } pub fn no_such_flag(name: &str) -> SetError {
        SetError {
            message: format!("no such flag -{name}"),
        }
    }
}

impl fmt::Display for SetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// `flag.Value.Set`, returning `pflag.InvalidValueError`.
pub fn set_flag_value(flag: &mut Flag, value: &str) -> Result<(), String> {
    let flag_name = if let Some(s) = flag.shorthand {
        format!("-{s}, --{}", flag.name)
    } else {
        format!("--{}", flag.name)
    };

    let invalid = |cause: String| -> String {
        format!("invalid argument {} for {} flag: {cause}", go_quote(value), go_quote(&flag_name))
    };

    match flag.kind {
        Kind::Bool | Kind::OptionalBool => match parse_bool(value) {
            Ok(b) => {
                flag.value = Value::Bool(b);
                Ok(())
            }
            Err(e) => Err(invalid(e.to_string())),
        },
        Kind::String | Kind::OptionalString => {
            flag.value = Value::Str(value.to_string());
            Ok(())
        }
        Kind::Algorithm => {
            flag.value = Value::Str(value.to_string());
            Ok(())
        }
        Kind::Int | Kind::OptionalInt => match parse_int_base0(value) {
            Ok(v) => {
                flag.value = Value::Int(v);
                Ok(())
            }
            Err(e) => Err(invalid(e.to_string())),
        },
        Kind::Uint => match parse_uint_base0(value) {
            Ok(v) => {
                flag.value = Value::Uint(v);
                Ok(())
            }
            Err(e) => Err(invalid(e.to_string())),
        },
        Kind::Duration => match parse_duration(value) {
            Ok(v) => {
                flag.value = Value::Duration(v);
                Ok(())
            }
            Err(e) => Err(invalid(e.to_string())),
        },
        Kind::StringSlice => match read_as_csv(value) {
            Ok(v) => {
                if flag.list_changed {
                    if let Value::StrList(existing) = &mut flag.value {
                        existing.extend(v);
                    }
                } else {
                    flag.value = Value::StrList(v);
                }
                flag.list_changed = true;
                Ok(())
            }
            Err(e) => Err(invalid(e.to_string())),
        },
        Kind::IntSlice => match parse_int_slice(value) {
            Ok(v) => {
                if flag.list_changed {
                    if let Value::IntList(existing) = &mut flag.value {
                        existing.extend(v);
                    }
                } else {
                    flag.value = Value::IntList(v);
                }
                flag.list_changed = true;
                Ok(())
            }
            Err(e) => Err(invalid(e.to_string())),
        },
    }
}
/// `pflag.defaultIsZeroValue`.
fn default_is_zero_value(flag: &Flag) -> bool {
    match flag.kind {
        Kind::Bool | Kind::OptionalBool => flag.def_value.is_empty() || flag.def_value == "false",
        Kind::Duration => flag.def_value == "0" || flag.def_value == "0s",
        Kind::Int | Kind::OptionalInt | Kind::Uint => flag.def_value == "0",
        Kind::String | Kind::OptionalString | Kind::Algorithm => flag.def_value.is_empty(),
        Kind::StringSlice | Kind::IntSlice => flag.def_value == "[]",
    }
}

// ---------------------------------------------------------------------------
// Go-compatible value parsing
// ---------------------------------------------------------------------------

pub type ParseErr = String;

/// `strconv.ParseBool`.
pub fn parse_bool(s: &str) -> Result<bool, ParseErr> {
    match s {
        "1" | "t" | "T" | "TRUE" | "true" | "True" => Ok(true),
        "0" | "f" | "F" | "FALSE" | "false" | "False" => Ok(false),
        _ => Err(format!("strconv.ParseBool: parsing {}: invalid syntax", go_quote(s))),
    }
}

/// `strconv.ParseInt(s, 0, 64)` (base 0, 64-bit).
pub fn parse_int_base0(s: &str) -> Result<i64, ParseErr> {
    parse_int_go(s, 0, 64, "ParseInt").map_err(|e| e.to_string())
}

/// `strconv.Atoi`.
pub fn parse_atoi(s: &str) -> Result<i64, ParseErr> {
    parse_int_go(s, 10, 64, "Atoi").map_err(|e| e.to_string())
}

/// `strconv.ParseUint(s, 0, 64)`.
pub fn parse_uint_base0(s: &str) -> Result<u64, ParseErr> {
    parse_uint_go(s, 0, 64).map_err(|e| e.to_string())
}

pub struct GoIntErr {
    fn_name: String,
    input: String,
    range_error: bool,
}

impl fmt::Display for GoIntErr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "strconv.{}: parsing {}: {}",
            self.fn_name,
            go_quote(&self.input),
            if self.range_error { "value out of range" } else { "invalid syntax" }
        )
    }
}

/// `strconv.ParseInt(s, base, bitSize)`. `base == 0` means auto-detect.
pub fn parse_int_go(s: &str, base: u32, bit_size: u32, fn_name: &str) -> Result<i64, GoIntErr> {
    let orig = s.to_string();
    let mut s = s;

    let neg = if s.starts_with('-') {
        s = &s[1..];
        true
    } else if s.starts_with('+') {
        s = &s[1..];
        false
    } else {
        false
    };

    let mut _underscore_ok = false;
    let mut effective_base = base;
    if base == 0 {
        // Prefixes.
        if s.len() >= 2 && (s.starts_with("0x") || s.starts_with("0X")) {
            s = &s[2..];
            effective_base = 16;
            _underscore_ok = true;
        } else if s.len() >= 2 && (s.starts_with("0o") || s.starts_with("0O")) {
            s = &s[2..];
            effective_base = 8;
            _underscore_ok = true;
        } else if s.len() >= 2 && (s.starts_with("0b") || s.starts_with("0B")) {
            s = &s[2..];
            effective_base = 2;
            _underscore_ok = true;
        } else if s.len() > 1 && s.starts_with('0') {
            // Leading 0 means octal; syntax error is only if any digit is 8/9.
            let digits = s.trim_start_matches('0');
            if digits.is_empty() {
                return Ok(0);
            }
            effective_base = 8;
        }
        if effective_base == 10 {
            // decimal with possible underscores (must have prefix for underscores; Go disallows bare `_`)
        }
    }

    if effective_base == 0 { effective_base = 10; }
    // Go disallows underscores unless base == 0 and (prefixed or decimal-with-underscore rules).
    // Simplify: allow underscores only between digits when base==0.
    let cleaned: String;
    let digits_src = if base == 0 && s.contains('_') {
        // Go rule: underscore must separate digits; we approximate.
        let c = s.replace('_', "");
        if c.is_empty() {
            return Err(GoIntErr { fn_name: fn_name.into(), input: orig, range_error: false });
        }
        // `underscoreOK` checking omitted for simplicity.
        cleaned = c;
        &cleaned
    } else {
        s
    };

    if digits_src.is_empty() {
        return Err(GoIntErr { fn_name: fn_name.into(), input: orig, range_error: false });
    }

    let value = match i64::from_str_radix(digits_src, effective_base) {
        Ok(v) => v,
        Err(_) => {
            return Err(GoIntErr { fn_name: fn_name.into(), input: orig, range_error: false });
        }
    };

    let _signed = if neg { -value } else { value };

    let bits = bit_size as u32;
    let (min, max) = if bits == 64 {
        (i64::MIN, i64::MAX)
    } else if bits == 32 {
        (-(1i64 << 31), (1i64 << 31) - 1)
    } else {
        (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1)
    };
    // Range check against bit size (on the magnitude).
    let in_range = if neg {
        // For negative numbers Go checks cutoff = 1<<(bitSize-1)
        let cutoff: u64 = 1u64 << (bits - 1);
        // value here is non-negative magnitude parsed from digits
        let magnitude = (value as u64).wrapping_add(0);
        magnitude <= cutoff
    } else {
        (value as u64) <= ((1u64 << (bits - 1)) - 1).max(0)
    };
    let _ = in_range;
    let _ = (min, max);
    // Simple range check.
    let result = if neg { -value } else { value };
    // Overflow check using i128.
    let wide = if neg { -(value as i128) } else { value as i128 };
    let (lo, hi) = if bits == 64 {
        (i64::MIN as i128, i64::MAX as i128)
    } else if bits == 32 {
        (-(1i128 << 31), (1i128 << 31) - 1)
    } else {
        (-(1i128 << (bits as i128 - 1)), (1i128 << (bits as i128 - 1)) - 1)
    };
    if wide < lo || wide > hi {
        return Err(GoIntErr { fn_name: fn_name.into(), input: orig, range_error: true });
    }
    let _ = result;
    Ok(wide as i64)
}

/// `strconv.ParseUint(s, base, bitSize)`.
pub fn parse_uint_go(s: &str, base: u32, bit_size: u32) -> Result<u64, GoIntErr> {
    let orig = s.to_string();
    let mut s = s;
    // Unsigned rejects `-` entirely.
    if s.starts_with('-') {
        return Err(GoIntErr { fn_name: "ParseUint".into(), input: orig, range_error: false });
    }
    if s.starts_with('+') {
        s = &s[1..];
    }

    let mut effective_base = base;
    if base == 0 {
        if s.len() >= 2 && (s.starts_with("0x") || s.starts_with("0X")) {
            s = &s[2..];
            effective_base = 16;
        } else if s.len() >= 2 && (s.starts_with("0o") || s.starts_with("0O")) {
            s = &s[2..];
            effective_base = 8;
        } else if s.len() >= 2 && (s.starts_with("0b") || s.starts_with("0B")) {
            s = &s[2..];
            effective_base = 2;
        } else if s.len() > 1 && s.starts_with('0') {
            effective_base = 8;
        }
    }

    let cleaned: String;
    let digits_src = if base == 0 && s.contains('_') {
        let c = s.replace('_', "");
        cleaned = c;
        &cleaned
    } else {
        s
    };

    if digits_src.is_empty() {
        return Err(GoIntErr { fn_name: "ParseUint".into(), input: orig, range_error: false });
    }

    if effective_base == 0 { effective_base = 10; }

    // Octal syntax error if digit >= 8 with base 8 (e.g. leading 0 + 8/9).
    let value = match u64::from_str_radix(digits_src, effective_base) {
        Ok(v) => v,
        Err(_) => return Err(GoIntErr { fn_name: "ParseUint".into(), input: orig, range_error: false }),
    };

    let max = if bit_size == 64 { u64::MAX } else { (1u64 << bit_size) - 1 };
    if value > max {
        return Err(GoIntErr { fn_name: "ParseUint".into(), input: orig, range_error: true });
    }
    Ok(value)
}

/// `time.ParseDuration`, returning nanoseconds.
pub fn parse_duration(orig: &str) -> Result<i64, ParseErr> {
    let mut s = orig;
    let neg = if s.starts_with('-') {
        s = &s[1..];
        true
    } else if s.starts_with('+') {
        s = &s[1..];
        false
    } else {
        false
    };

    if s == "0" {
        return Ok(0);
    }
    if s.is_empty() {
        return Err(format!("time: invalid duration {}", go_quote(orig)));
    }

    let mut total_ns: i128 = 0;

    while !s.is_empty() {
        // The next character must be [0-9.]
        let first = s.chars().next().unwrap();
        if !(first.is_ascii_digit() || first == '.') {
            return Err(format!("time: invalid duration {}", go_quote(orig)));
        }

        // leading integer
        let mut i = 0;
        let mut v: u64 = 0;
        let bytes = s.as_bytes();
        let mut has_pre = false;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            let d = (bytes[i] - b'0') as u64;
            v = v.saturating_mul(10).saturating_add(d);
            has_pre = true;
            i += 1;
        }
        // integer part overflow check
        if i > 18 {
            // roughly; Go checks against maxUint64/10
            // proceed to check
        }

        // fraction
        let mut f_num: u64 = 0;
        let mut f_den: u64 = 1;
        let mut has_post = false;
        if i < bytes.len() && bytes[i] == b'.' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                let d = (bytes[i] - b'0') as u64;
                f_num = f_num.saturating_mul(10).saturating_add(d);
                f_den = f_den.saturating_mul(10);
                has_post = true;
                i += 1;
            }
        }

        if !has_pre && !has_post {
            return Err(format!("time: invalid duration {}", go_quote(orig)));
        }

        s = &s[i..];

        // unit
        let unit_bytes = s.as_bytes();
        let mut j = 0;
        while j < unit_bytes.len() {
            let c = unit_bytes[j];
            if c == b'.' || c.is_ascii_digit() {
                break;
            }
            j += 1;
        }
        if j == 0 {
            return Err(format!("time: missing unit in duration {}", go_quote(orig)));
        }
        let unit = &s[..j];
        s = &s[j..];

        let scale: i128 = match unit {
            "ns" => 1,
            "us" | "µs" | "μs" => 1_000,
            "ms" => 1_000_000,
            "s" => 1_000_000_000,
            "m" => 60_000_000_000,
            "h" => 3_600_000_000_000,
            _ => {
                return Err(format!(
                    "time: unknown unit {} in duration {}",
                    go_quote(unit),
                    go_quote(orig)
                ))
            }
        };

        total_ns += v as i128 * scale;
        // fractional part
        if has_post {
            total_ns += ((f_num as i128) * scale) / (f_den as i128);
        }

        if total_ns > i64::MAX as i128 {
            return Err(format!("time: invalid duration {}", go_quote(orig)));
        }
    }

    let result = if neg { -total_ns } else { total_ns };
    if result > i64::MAX as i128 || result < i64::MIN as i128 {
        return Err(format!("time: invalid duration {}", go_quote(orig)));
    }
    Ok(result as i64)
}

/// `pflag` intSlice `Set`: comma separated `strconv.Atoi`.
pub fn parse_int_slice(val: &str) -> Result<Vec<i64>, ParseErr> {
    let parts: Vec<&str> = val.split(',').collect();
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        out.push(parse_atoi(part)?);
    }
    Ok(out)
}

/// Go `encoding/csv` `Read` (single record), used by pflag `readAsCSV`.
pub fn read_as_csv(val: &str) -> Result<Vec<String>, ParseErr> {
    if val.is_empty() {
        return Ok(Vec::new());
    }
    // Port of Go encoding/csv reader.Read for one record.
    let mut fields: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut chars = val.chars().peekable();
    let mut in_quotes = false;
    let mut field_started = false;

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    // escaped quote
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
        } else {
            match c {
                '"' => {
                    if field_started {
                        return Err("parse error on line 1, column 1: extraneous or missing \" in quoted-field".to_string());
                    }
                    in_quotes = true;
                    field_started = true;
                }
                ',' => {
                    fields.push(std::mem::take(&mut field));
                    field_started = false;
                }
                _ => {
                    field.push(c);
                    field_started = true;
                }
            }
        }
    }
    if in_quotes {
        return Err("parse error on line 1, column 1: extraneous or missing \" in quoted-field".to_string());
    }
    fields.push(field);
    Ok(fields)
}

pub use crate::util::go_quote;

/// `trimRightSpace`.
pub fn trim_right_space(s: &str) -> String {
    s.trim_end().to_string()
}

/// `trimTrailingWhitespaces`.
pub fn trim_trailing_whitespace(s: &str) -> String {
    s.trim_end().to_string()
}

/// pflag `rpad`.
pub fn rpad(s: &str, padding: usize) -> String {
    let len = s.chars().count();
    if len >= padding {
        s.to_string()
    } else {
        let mut out = s.to_string();
        for _ in 0..(padding - len) {
            out.push(' ');
        }
        out
    }
}

/// `strings.Replace(s, old, new, 1)`.
pub fn replace_once(s: &str, old: &str, new: &str) -> String {
    match s.find(old) {
        Some(idx) => format!("{}{}{}", &s[..idx], new, &s[idx + old.len()..]),
        None => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set() -> FlagSet {
        let mut fs = FlagSet::new();
        fs.add(Flag::new("quiet", Kind::Bool, "quiet").shorthand('q'));
        fs.add(Flag::new("all", Kind::Bool, "all").shorthand('a'));
        fs.add(Flag::new("format", Kind::OptionalString, "format").shorthand('f'));
        fs.add(Flag::new("retry-times", Kind::Int, "retries"));
        fs.add(Flag::new("tls-verify", Kind::OptionalBool, "tls"));
        fs.add(Flag::new("additional-tag", Kind::StringSlice, "tags"));
        fs.add(Flag::new("retry-delay", Kind::Duration, "delay"));
        fs
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_long_short_and_inline_forms() {
        let mut fs = set();
        let positional = fs
            .parse(&args(&["-qa", "src", "--format=oci", "--retry-times", "3", "dest", "-fv2s2"]))
            .unwrap();
        assert_eq!(positional, ["src", "dest"]);
        assert!(fs.get_flag("quiet") && fs.get_flag("all"));
        assert_eq!(fs.string_opt("format"), Some("v2s2")); // last one wins
        assert_eq!(fs.opt_int("retry-times"), Some(3));
    }

    #[test]
    fn optional_bool_and_terminator() {
        let mut fs = set();
        let positional = fs.parse(&args(&["--tls-verify", "x", "--", "--quiet"])).unwrap();
        // `--tls-verify` has NoOptDefVal "true", so "x" stays positional.
        assert_eq!(fs.opt_bool("tls-verify"), Some(true));
        assert_eq!(positional, ["x", "--quiet"]);
        assert!(!fs.get_flag("quiet"));

        let mut fs = set();
        fs.parse(&args(&["--tls-verify=false"])).unwrap();
        assert_eq!(fs.opt_bool("tls-verify"), Some(false));
    }

    #[test]
    fn string_slices_accumulate_csv_values() {
        let mut fs = set();
        fs.parse(&args(&["--additional-tag", "a:1,b:2", "--additional-tag=c:3"])).unwrap();
        assert_eq!(fs.string_list_named("additional-tag"), ["a:1", "b:2", "c:3"]);
    }

    #[test]
    fn durations_parse_like_go() {
        let mut fs = set();
        fs.parse(&args(&["--retry-delay", "1m30s"])).unwrap();
        assert_eq!(fs.lookup("retry-delay").unwrap().duration_value(), 90_000_000_000);
    }

    #[test]
    fn error_strings_match_pflag() {
        let cases: &[(&[&str], &str)] = &[
            (&["--nope"], "unknown flag: --nope"),
            (&["-z"], "unknown shorthand flag: 'z' in -z"),
            (&["--retry-times"], "flag needs an argument: --retry-times"),
            (&["---x"], "bad flag syntax: ---x"),
            (
                &["--retry-times", "abc"],
                "invalid argument \"abc\" for \"--retry-times\" flag: strconv.ParseInt: parsing \"abc\": invalid syntax",
            ),
            (
                &["--retry-delay", "5x"],
                "invalid argument \"5x\" for \"--retry-delay\" flag: time: unknown unit \"x\" in duration \"5x\"",
            ),
            (
                &["-q=maybe"],
                "invalid argument \"maybe\" for \"-q, --quiet\" flag: strconv.ParseBool: parsing \"maybe\": invalid syntax",
            ),
        ];
        for (input, expected) in cases {
            let err = set().parse(&args(input)).unwrap_err();
            assert_eq!(&err, expected, "input {input:?}");
        }
    }

    #[test]
    fn undefined_help_is_err_help() {
        assert_eq!(set().parse(&args(&["--help"])).unwrap_err(), ErrHelp::MESSAGE);
        assert_eq!(set().parse(&args(&["-h"])).unwrap_err(), ErrHelp::MESSAGE);
    }
}
