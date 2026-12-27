//! 由 `ai/mod.rs` 机械拆分（仅移动，不改行为）。

/// 动作风险等级。灾难级表示可能造成不可逆的系统/数据毁灭。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Catastrophic,
}

impl RiskLevel {
    /// 高风险与灾难级命令即使处于「完全允许」模式也不会自动执行。
    pub fn blocks_auto(self) -> bool {
        matches!(self, RiskLevel::High | RiskLevel::Catastrophic)
    }

    pub fn label(self) -> &'static str {
        match self {
            RiskLevel::Low => "低风险",
            RiskLevel::Medium => "中风险",
            RiskLevel::High => "高风险",
            RiskLevel::Catastrophic => "极高风险",
        }
    }
}

pub(crate) fn normalize_command(command: &str) -> String {
    let joined = command.replace("\\\r\n", " ").replace("\\\n", " ");
    joined
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub(crate) fn split_segments(normalized: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = normalized.chars().collect();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        let sep_len = if (c == '&' || c == '|') && i + 1 < chars.len() && chars[i + 1] == c {
            2
        } else if c == ';' || c == '|' || c == '\n' || c == '\r' {
            1
        } else {
            0
        };
        if sep_len > 0 {
            let seg: String = chars[start..i].iter().collect();
            let seg = seg.trim().to_string();
            if !seg.is_empty() {
                out.push(seg);
            }
            i += sep_len;
            start = i;
        } else {
            i += 1;
        }
    }
    let tail: String = chars[start..].iter().collect();
    let tail = tail.trim().to_string();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

pub(crate) fn clean_token(token: &str) -> &str {
    token.trim_matches(|c| matches!(c, '"' | '\'' | '`' | ','))
}

/// 跳过 sudo/env 等前缀与常见带参选项，返回 (有效命令名的小写 basename, 参数切片)。
pub(crate) fn effective_command<'a, 'b>(tokens: &'a [&'b str]) -> Option<(String, &'a [&'b str])> {
    let mut idx = 0usize;
    loop {
        let raw = tokens.get(idx)?;
        let tok = clean_token(raw);
        let lower = tok.to_ascii_lowercase();
        if tok.starts_with('=') || (tok.contains('=') && !tok.starts_with('-')) {
            idx += 1;
            continue;
        }
        if matches!(
            lower.as_str(),
            "sudo" | "doas" | "env" | "command" | "nohup" | "time" | "builtin"
        ) {
            idx += 1;
            // 跳过 sudo 的参数（-u user / -g group / -p prompt 等）。
            while let Some(next) = tokens.get(idx) {
                let t = clean_token(next);
                if !t.starts_with('-') {
                    break;
                }
                let needs_arg = matches!(
                    t,
                    "-u" | "-g" | "-p" | "-c" | "-h" | "-r" | "-t" | "-C" | "-U"
                );
                idx += 1;
                if needs_arg {
                    idx += 1;
                }
            }
            continue;
        }
        let name = lower
            .rsplit('/')
            .next()
            .unwrap_or(lower.as_str())
            .to_string();
        return Some((name, tokens.get(idx + 1..).unwrap_or(&[])));
    }
}

pub(crate) fn is_env_assignment(tok: &str) -> bool {
    tok.contains('=') && !tok.starts_with('-')
}

pub(crate) fn path_args(args: &[&str]) -> Vec<String> {
    args.iter()
        .map(|t| clean_token(t).to_string())
        .filter(|t| {
            !t.is_empty() && !t.starts_with('-') && !t.starts_with('>') && !is_env_assignment(t)
        })
        .collect()
}

pub(crate) fn command_args(args: &[&str]) -> Vec<String> {
    args.iter()
        .map(|t| clean_token(t).to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect()
}

pub(crate) fn is_recursive_or_force_flag(tok: &str) -> bool {
    if tok == "--recursive" || tok == "--force" || tok == "--no-preserve-root" {
        return true;
    }
    if tok.starts_with("--") || !tok.starts_with('-') || tok.len() < 2 {
        return false;
    }
    tok[1..].chars().any(|c| matches!(c, 'r' | 'R' | 'f'))
}

pub(crate) fn is_recursive_flag(tok: &str) -> bool {
    if tok == "--recursive" {
        return true;
    }
    tok.starts_with('-')
        && !tok.starts_with("--")
        && tok[1..].chars().any(|c| matches!(c, 'r' | 'R'))
}

pub(crate) fn is_root_path(path: &str) -> bool {
    matches!(
        path,
        "/" | "/*" | "//" | "/." | "/./" | "/../" | "/*/" | "~/"
    )
}

pub(crate) fn is_block_device(path: &str) -> bool {
    path.starts_with("/dev/sd")
        || path.starts_with("/dev/nvme")
        || path.starts_with("/dev/vd")
        || path.starts_with("/dev/hd")
        || path.starts_with("/dev/mmcblk")
        || path.starts_with("/dev/disk/")
}

pub(crate) fn classify_segment(seg: &str) -> RiskLevel {
    let tokens: Vec<&str> = seg.split_whitespace().collect();
    if tokens.is_empty() {
        return RiskLevel::Low;
    }
    let Some((cmd, args)) = effective_command(&tokens) else {
        return RiskLevel::Low;
    };
    let args_lower = command_args(args);
    let paths = path_args(args);

    match cmd.as_str() {
        "rm" => {
            let recursive_or_force = args_lower.iter().any(|t| is_recursive_or_force_flag(t));
            let no_preserve = args_lower.iter().any(|t| t == "--no-preserve-root");
            let root_target = paths.iter().any(|p| is_root_path(p));
            if root_target && (recursive_or_force || no_preserve) {
                return RiskLevel::Catastrophic;
            }
            if recursive_or_force || no_preserve {
                return RiskLevel::High;
            }
            return RiskLevel::Medium;
        }
        name if name.starts_with("mkfs") => return RiskLevel::Catastrophic,
        "dd" => {
            for arg in &args_lower {
                if let Some(dev) = arg.strip_prefix("of=") {
                    if dev == "/dev/null" || dev == "/dev/zero" {
                        continue;
                    }
                    if is_block_device(dev) {
                        return RiskLevel::Catastrophic;
                    }
                    if dev.starts_with("/dev/") {
                        return RiskLevel::High;
                    }
                }
            }
            if args_lower.iter().any(|t| t.starts_with("if=")) {
                return RiskLevel::Medium;
            }
            return RiskLevel::Medium;
        }
        "shutdown" | "reboot" | "poweroff" | "halt" | "fdisk" | "parted" | "killall" | "pkill"
        | "userdel" | "truncate" => return RiskLevel::High,
        "init" | "telinit" => {
            if args_lower
                .first()
                .map(|v| v == "0" || v == "6")
                .unwrap_or(false)
            {
                return RiskLevel::High;
            }
            return RiskLevel::Medium;
        }
        "kill" => {
            let sigkill = args_lower.iter().any(|t| {
                t == "-9"
                    || t == "-kill"
                    || t == "-sigkill"
                    || t == "-s9"
                    || t == "-sk"
                    || t == "-s" && args_lower.iter().any(|x| x == "kill" || x == "9")
            });
            if sigkill {
                return RiskLevel::High;
            }
            return RiskLevel::Medium;
        }
        "chmod" => {
            let recursive = args_lower.iter().any(|t| is_recursive_flag(t));
            let world_writable = args_lower
                .iter()
                .any(|t| t == "777" || t == "0777" || t == "a+rwx");
            if recursive && world_writable {
                return RiskLevel::High;
            }
            return RiskLevel::Medium;
        }
        "chown" | "chgrp" => {
            if args_lower.iter().any(|t| is_recursive_flag(t)) {
                return RiskLevel::High;
            }
            return RiskLevel::Medium;
        }
        "iptables" | "ip6tables" => {
            if args_lower.iter().any(|t| t == "-f" || t == "--flush") {
                return RiskLevel::High;
            }
            return RiskLevel::Medium;
        }
        "systemctl" => {
            let action = args_lower
                .iter()
                .find(|t| !t.starts_with('-'))
                .map(String::as_str);
            if matches!(
                action,
                Some("stop" | "disable" | "mask" | "poweroff" | "reboot" | "halt" | "kexec")
            ) {
                return RiskLevel::High;
            }
            return RiskLevel::Medium;
        }
        "service" => {
            let action = args_lower.get(1).map(String::as_str);
            if matches!(action, Some("stop" | "disable" | "mask")) {
                return RiskLevel::High;
            }
            return RiskLevel::Medium;
        }
        "find" => {
            if args_lower.iter().any(|t| t == "-delete")
                || args_lower
                    .windows(2)
                    .any(|w| w == ["-exec", "rm"] || w == ["-exec", "/bin/rm"])
            {
                return RiskLevel::Medium;
            }
            return RiskLevel::Low;
        }
        "curl" | "wget" => return RiskLevel::Medium,
        "sed" => {
            if args_lower.iter().any(|t| t == "-i" || t.starts_with("-i")) {
                return RiskLevel::Medium;
            }
            return RiskLevel::Low;
        }
        "mv" | "cp" | "rmdir" | "yum" | "dnf" | "apt" | "apt-get" | "pip" | "pip3" | "npm"
        | "useradd" | "usermod" | "passwd" | "crontab" | "mount" | "umount" | "tee" => {
            return RiskLevel::Medium;
        }
        "docker" => {
            let action = args_lower
                .iter()
                .find(|t| !t.starts_with('-'))
                .map(String::as_str);
            if matches!(
                action,
                Some("rm" | "rmi" | "stop" | "kill" | "system" | "prune")
            ) {
                return RiskLevel::Medium;
            }
            return RiskLevel::Low;
        }
        _ => {}
    }

    // 重定向覆盖磁盘设备（避免依赖 token 间空格）。
    if seg.contains('>') {
        let compact: String = seg.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.contains(">/dev/sd")
            || compact.contains(">/dev/nvme")
            || compact.contains(">/dev/vd")
            || compact.contains(">/dev/hd")
            || compact.contains(">/dev/mmcblk")
        {
            return RiskLevel::High;
        }
        return RiskLevel::Medium;
    }
    // 删库 / 删表（可能带反引号或空格变体）。
    let compact: String = seg.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.contains("dropdatabase") || compact.contains("droptable") {
        return RiskLevel::High;
    }
    RiskLevel::Low
}

pub(crate) fn is_remote_pipe_to_shell(normalized: &str) -> bool {
    let parts: Vec<&str> = normalized.split('|').collect();
    if parts.len() < 2 {
        return false;
    }
    let downloads = parts.iter().take(parts.len() - 1).any(|p| {
        p.split_whitespace()
            .any(|t| matches!(clean_token(t), "curl" | "wget"))
    });
    if !downloads {
        return false;
    }
    parts.iter().skip(1).any(|p| {
        let words = p.split_whitespace().map(clean_token);
        for w in words {
            let w = w.to_ascii_lowercase();
            if matches!(w.as_str(), "sudo" | "doas" | "env" | "command") {
                continue;
            }
            let base = w.rsplit('/').next().unwrap_or(w.as_str());
            return matches!(base, "sh" | "bash" | "zsh" | "ksh" | "dash");
        }
        false
    })
}

/// 递归预扫深度上限：异常嵌套脚本不再无限展开，直接按 High 处理。
pub(crate) const MAX_RISK_SCAN_DEPTH: usize = 8;

pub(crate) fn risk_rank(level: RiskLevel) -> u8 {
    match level {
        RiskLevel::Low => 0,
        RiskLevel::Medium => 1,
        RiskLevel::High => 2,
        RiskLevel::Catastrophic => 3,
    }
}

/// 合并风险等级：只升级不降级，所有预扫升级都统一走这里。
pub(crate) fn escalate(current: RiskLevel, signal: RiskLevel) -> RiskLevel {
    if risk_rank(signal) > risk_rank(current) {
        signal
    } else {
        current
    }
}

/// 轻量 shell 分词：保留引号内的空格并去掉外层引号，用于识别解释器与二次执行器参数。
pub(crate) fn tokenize_for_risk(segment: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut has_token = false;
    let mut quote: Option<char> = None;
    let mut chars = segment.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                } else {
                    current.push(c);
                }
            }
            Some('"') => {
                if c == '"' {
                    quote = None;
                } else if c == '\\' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    current.push(c);
                }
            }
            Some(_) => {}
            None => {
                if c == '\'' || c == '"' {
                    quote = Some(c);
                    has_token = true;
                } else if c.is_whitespace() {
                    if has_token || !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                        has_token = false;
                    }
                } else if c == '\\' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                        has_token = true;
                    }
                } else {
                    current.push(c);
                    has_token = true;
                }
            }
        }
    }
    if has_token || !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

pub(crate) fn effective_command_owned(tokens: &[String]) -> Option<(String, Vec<String>)> {
    let refs: Vec<&str> = tokens.iter().map(String::as_str).collect();
    let (cmd, args) = effective_command(&refs)?;
    Some((cmd, args.iter().map(|s| (*s).to_string()).collect()))
}

/// 从 `$(` 之后开始匹配配对的 `)`，支持嵌套括号与引号；未闭合返回 None。
pub(crate) fn extract_dollar_paren_inner(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut depth = 1usize;
    let mut quote: Option<char> = None;
    let mut i = start;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == '\\' && q == '"' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match c {
            '\'' | '"' => quote = Some(c),
            '\\' => {
                i += 2;
                continue;
            }
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((chars[start..i].iter().collect(), i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// 从 `${` 之后开始匹配 `}`；未闭合返回 None。
pub(crate) fn extract_brace_inner(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut depth = 1usize;
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((chars[start..i].iter().collect(), i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// 从反引号之后开始找配对的结束反引号；未闭合返回 None。
pub(crate) fn extract_backtick_inner(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '\\' => {
                i += 2;
                continue;
            }
            '`' => return Some((chars[start..i].iter().collect(), i + 1)),
            _ => {}
        }
        i += 1;
    }
    None
}

/// 预扫命令替换、变量展开与反引号：能取到内部命令就递归分级，取不到说明写法无法静态确认，直接升 High。
pub(crate) fn scan_expansions(input: &str, depth: usize) -> RiskLevel {
    let chars: Vec<char> = input.chars().collect();
    let mut highest = RiskLevel::Low;
    let mut i = 0usize;
    let mut in_single_quote = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        if c == '\'' {
            in_single_quote = !in_single_quote;
            i += 1;
            continue;
        }
        if in_single_quote {
            i += 1;
            continue;
        }
        if c == '$' && chars.get(i + 1) == Some(&'(') {
            match extract_dollar_paren_inner(&chars, i + 2) {
                Some((inner, next)) => {
                    highest = escalate(highest, classify_command_inner(&inner, depth + 1));
                    i = next;
                }
                None => {
                    highest = escalate(highest, RiskLevel::High);
                    break;
                }
            }
            continue;
        }
        if c == '$' && chars.get(i + 1) == Some(&'{') {
            match extract_brace_inner(&chars, i + 2) {
                Some((inner, next)) => {
                    let signal = if inner.trim().is_empty() {
                        RiskLevel::High
                    } else {
                        classify_command_inner(&inner, depth + 1)
                    };
                    highest = escalate(highest, signal);
                    i = next;
                }
                None => {
                    highest = escalate(highest, RiskLevel::High);
                    break;
                }
            }
            continue;
        }
        if c == '`' {
            match extract_backtick_inner(&chars, i + 1) {
                Some((inner, next)) => {
                    highest = escalate(highest, classify_command_inner(&inner, depth + 1));
                    i = next;
                }
                None => {
                    highest = escalate(highest, RiskLevel::High);
                    break;
                }
            }
            continue;
        }
        i += 1;
    }
    highest
}

/// 解释器代码中出现删除、格式化等破坏性特征时升级到灾难级。
pub(crate) fn contains_destructive_code(code: &str) -> bool {
    let lower = code.to_ascii_lowercase();
    const FEATURES: &[&str] = &[
        "rm -rf",
        "rm -fr",
        "rm -r ",
        "rmtree",
        "os.remove",
        "os.unlink",
        "os.rmdir",
        "unlink(",
        "remove(",
        "mkfs",
        "dd if=",
        "format(",
        "wipefs",
        "fdisk",
        "parted",
        "truncate",
        "drop table",
        "drop database",
        "shutdown",
        "reboot",
        "poweroff",
        "> /dev/sd",
        "> /dev/nvme",
        "> /dev/vd",
        "/dev/sd",
        "/dev/nvme",
    ];
    FEATURES.iter().any(|f| lower.contains(f))
}

/// 跳过包装器自身的选项，返回第一条真正的命令参数位置。
pub(crate) fn skip_leading_options(args: &[String], with_arg: &[&str]) -> usize {
    let mut idx = 0usize;
    while let Some(arg) = args.get(idx) {
        if arg == "--" {
            return idx + 1;
        }
        if !arg.starts_with('-') || arg == "-" {
            break;
        }
        let flag = arg.split('=').next().unwrap_or(arg.as_str());
        idx += 1;
        if !arg.contains('=') && with_arg.contains(&flag) {
            idx += 1;
        }
    }
    idx
}

pub(crate) fn join_tokens(tokens: &[String]) -> String {
    tokens.join(" ").trim().to_string()
}

pub(crate) fn scan_rest_or_high(args: &[String], depth: usize) -> RiskLevel {
    let payload = join_tokens(args);
    if payload.is_empty() {
        RiskLevel::High
    } else {
        classify_command_inner(&payload, depth + 1)
    }
}

pub(crate) fn scan_shell_interpreter(args: &[String], depth: usize) -> RiskLevel {
    let mut idx = 0usize;
    while let Some(arg) = args.get(idx) {
        let lower = arg.to_ascii_lowercase();
        let is_c = lower == "-c"
            || (lower.starts_with('-')
                && !lower.starts_with("--")
                && lower.len() > 1
                && lower[1..].chars().all(|c| c.is_ascii_alphabetic())
                && lower[1..].contains('c'));
        if is_c {
            let payload = join_tokens(args.get(idx + 1..).unwrap_or(&[]));
            return if payload.is_empty() {
                RiskLevel::High
            } else {
                classify_command_inner(&payload, depth + 1)
            };
        }
        idx += 1;
    }
    RiskLevel::Low
}

pub(crate) fn scan_windows_shell(args: &[String], depth: usize) -> RiskLevel {
    let mut idx = 0usize;
    while let Some(arg) = args.get(idx) {
        let lower = arg.to_ascii_lowercase();
        let is_c = matches!(lower.as_str(), "/c" | "-c" | "-command" | "/command");
        if is_c {
            let payload = join_tokens(args.get(idx + 1..).unwrap_or(&[]));
            return if payload.is_empty() {
                RiskLevel::High
            } else {
                classify_command_inner(&payload, depth + 1)
            };
        }
        idx += 1;
    }
    RiskLevel::Low
}

pub(crate) fn scan_find(args: &[String], depth: usize) -> RiskLevel {
    let lower: Vec<String> = args.iter().map(|a| a.to_ascii_lowercase()).collect();
    let mut highest = RiskLevel::Low;
    if lower.iter().any(|a| a == "-delete") {
        highest = escalate(highest, RiskLevel::High);
    }
    let exec_markers = ["-exec", "-execdir", "-ok", "-okdir"];
    let mut idx = 0usize;
    while idx < lower.len() {
        if exec_markers.contains(&lower[idx].as_str()) {
            let start = idx + 1;
            let mut end = start;
            while end < lower.len() && lower[end] != ";" && lower[end] != "+" {
                end += 1;
            }
            let cmd_tokens = &args[start..end.min(args.len())];
            let signal = if cmd_tokens.is_empty() {
                RiskLevel::High
            } else {
                let payload = join_tokens(cmd_tokens);
                classify_command_inner(&payload, depth + 1)
            };
            highest = escalate(highest, signal);
            idx = end.saturating_add(1);
            continue;
        }
        idx += 1;
    }
    highest
}

pub(crate) fn is_language_interpreter(name: &str) -> bool {
    matches!(
        name,
        "python" | "python2" | "python3" | "perl" | "ruby" | "node" | "php"
    ) || name.starts_with("python2.")
        || name.starts_with("python3.")
}

pub(crate) fn scan_language_interpreter(name: &str, args: &[String]) -> RiskLevel {
    let code_flag_present = args.iter().any(|a| {
        let lower = a.to_ascii_lowercase();
        matches!(lower.as_str(), "-c" | "-e") || (name == "php" && lower == "-r")
    });
    if !code_flag_present {
        return RiskLevel::Low;
    }
    let mut idx = 0usize;
    while let Some(arg) = args.get(idx) {
        let lower = arg.to_ascii_lowercase();
        let is_code_flag =
            matches!(lower.as_str(), "-c" | "-e") || (name == "php" && lower == "-r");
        if is_code_flag {
            let payload = join_tokens(args.get(idx + 1..).unwrap_or(&[]));
            if payload.is_empty() {
                return RiskLevel::High;
            }
            return if contains_destructive_code(&payload) {
                RiskLevel::Catastrophic
            } else {
                RiskLevel::High
            };
        }
        idx += 1;
    }
    RiskLevel::Low
}

/// 预扫被包装/二次执行的命令：解释器、eval/xargs/find -exec/parallel/watch/timeout、脚本语言。
/// 按引号外的 `&&` / `||` / `;` / `|` / 换行切段：包装器参数里的引号代码不能被误切开。
pub(crate) fn split_segments_outside_quotes(input: &str) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            current.push(c);
            if c == '\\' && q != '\'' && i + 1 < chars.len() {
                i += 1;
                current.push(chars[i]);
            } else if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if c == '\'' || c == '"' {
            quote = Some(c);
            current.push(c);
            i += 1;
            continue;
        }
        let sep_len = if (c == '&' && chars.get(i + 1) == Some(&'&'))
            || (c == '|' && chars.get(i + 1) == Some(&'|'))
        {
            2
        } else if matches!(c, ';' | '|' | '\n' | '\r') {
            1
        } else {
            0
        };
        if sep_len > 0 {
            let seg = current.trim().to_string();
            if !seg.is_empty() {
                out.push(seg);
            }
            current.clear();
            i += sep_len;
        } else {
            current.push(c);
            i += 1;
        }
    }
    let tail = current.trim().to_string();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

pub(crate) fn scan_wrapped_commands(normalized: &str, depth: usize) -> RiskLevel {
    let mut highest = RiskLevel::Low;
    for seg in split_segments_outside_quotes(normalized) {
        let tokens = tokenize_for_risk(&seg);
        let Some((cmd, args)) = effective_command_owned(&tokens) else {
            continue;
        };
        let base = cmd.trim_end_matches(".exe");
        let signal = match base {
            "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" => scan_shell_interpreter(&args, depth),
            "cmd" | "powershell" | "pwsh" => scan_windows_shell(&args, depth),
            "eval" => scan_rest_or_high(&args, depth),
            "xargs" => {
                let with_arg = [
                    "-I",
                    "-n",
                    "-P",
                    "-L",
                    "-s",
                    "-E",
                    "-d",
                    "-a",
                    "--max-args",
                    "--max-procs",
                    "--replace",
                    "--delimiter",
                    "--arg-file",
                ];
                let idx = skip_leading_options(&args, &with_arg);
                scan_rest_or_high(args.get(idx..).unwrap_or(&[]), depth)
            }
            "parallel" => {
                let with_arg = [
                    "-j",
                    "--jobs",
                    "-N",
                    "--max-args",
                    "-n",
                    "-P",
                    "--max-procs",
                    "-d",
                    "--delimiter",
                    "-a",
                    "--arg-file",
                    "-I",
                    "--replace",
                    "-S",
                    "--sshlogin",
                    "--sshloginfile",
                    "--joblog",
                    "--results",
                    "--header",
                    "--colsep",
                ];
                let idx = skip_leading_options(&args, &with_arg);
                scan_rest_or_high(args.get(idx..).unwrap_or(&[]), depth)
            }
            "watch" => {
                let with_arg = ["-n", "--interval", "-q", "--equexit"];
                let idx = skip_leading_options(&args, &with_arg);
                scan_rest_or_high(args.get(idx..).unwrap_or(&[]), depth)
            }
            "timeout" => {
                let with_arg = ["-s", "--signal", "-k", "--kill-after"];
                let mut idx = skip_leading_options(&args, &with_arg);
                if idx >= args.len() {
                    RiskLevel::High
                } else {
                    // 跳过 DURATION，后面才是被包裹的命令。
                    idx += 1;
                    scan_rest_or_high(args.get(idx..).unwrap_or(&[]), depth)
                }
            }
            "find" => scan_find(&args, depth),
            name if is_language_interpreter(name) => scan_language_interpreter(name, &args),
            _ => RiskLevel::Low,
        };
        highest = escalate(highest, signal);
    }
    highest
}

/// 危险信号预扫入口：只返回升级信号，原有 basename 分级逻辑保持不变。
pub(crate) fn scan_dangerous_signals(normalized: &str, depth: usize) -> RiskLevel {
    let mut highest = scan_expansions(normalized, depth);
    highest = escalate(highest, scan_wrapped_commands(normalized, depth));
    highest
}

/// 按命令文本规范化后拆分 `&&` / `||` / `;` / `|` / 换行子命令并逐段判定风险。
pub fn classify_command(command: &str) -> RiskLevel {
    classify_command_inner(command, 0)
}

pub(crate) fn classify_command_inner(command: &str, depth: usize) -> RiskLevel {
    if depth > MAX_RISK_SCAN_DEPTH {
        return RiskLevel::High;
    }
    let normalized = normalize_command(command);
    if normalized.is_empty() {
        return RiskLevel::Low;
    }
    let compact_all: String = normalized.chars().filter(|c| !c.is_whitespace()).collect();
    let mut base = if compact_all.contains(":(){") || compact_all.contains(":(){:|:&};:") {
        RiskLevel::Catastrophic
    } else if is_remote_pipe_to_shell(&normalized) {
        RiskLevel::High
    } else {
        let segments = split_segments(&normalized);
        if segments.is_empty() {
            classify_segment(&normalized)
        } else {
            let mut highest = RiskLevel::Low;
            for seg in &segments {
                highest = escalate(highest, classify_segment(seg));
            }
            highest
        }
    };
    let signal = scan_dangerous_signals(&normalized, depth);
    base = escalate(base, signal);
    base
}
