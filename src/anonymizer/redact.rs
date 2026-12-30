use std::collections::{HashMap, HashSet};
use regex::{Captures, Regex};
use super::AnonymizeSettings;
use super::patterns::*;

/// Characters that count as word characters for `\b` in the `regex` crate.
fn is_regex_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Build the combined case-insensitive regex for all participant names.
///
/// `\b` is added on each side only when the name actually starts/ends with a
/// word character. Names like `🐱 Alex`, `Alex 🐱`, `~Alex` or `John (work)`
/// have non-word edge characters, and would never match with a fixed
/// `\b(name)\b` pattern.
pub(super) fn build_names_regex(names: &[String]) -> Result<Regex, regex::Error> {
    let parts: Vec<String> = names
        .iter()
        .map(|name| {
            let start = match name.chars().next() {
                Some(c) if is_regex_word_char(c) => r"\b",
                _ => "",
            };
            let end = match name.chars().last() {
                Some(c) if is_regex_word_char(c) => r"\b",
                _ => "",
            };
            format!("{}{}{}", start, regex::escape(name), end)
        })
        .collect();
    Regex::new(&format!(r"(?i)({})", parts.join("|")))
}

pub(super) struct ParticipantMap {
    pub(super) names_re: Option<Regex>,
    pub(super) name_map: HashMap<String, String>,
    pub(super) name_map_lower: HashMap<String, String>,
    pub(super) placeholders: Vec<(String, String)>,
}

impl ParticipantMap {
    pub(super) fn empty() -> Self {
        Self {
            names_re: None,
            name_map: HashMap::new(),
            name_map_lower: HashMap::new(),
            placeholders: Vec::new(),
        }
    }
}

const ALIAS_STOP_WORDS: &[&str] = &[
    "deleted", "account", "user", "work", "home", "channel", "chat", "group", "bot",
    "удалённый", "удаленный", "аккаунт", "пользователь",
    "de", "van", "von", "der", "den", "da", "di", "du", "la", "le", "del", "della",
    "bin", "ibn", "al", "el", "the", "of", "and",
    "де", "фон", "ван", "дер", "ден", "ла", "ле", "да", "ди", "ду", "оглы", "кызы", "им",
];

fn is_deleted_account(name: &str) -> bool {
    matches!(
        name.trim().to_lowercase().as_str(),
        "deleted account"
            | "deleted user"
            | "удалённый аккаунт"
            | "удаленный аккаунт"
            | "удалённый пользователь"
            | "удаленный пользователь"
    )
}

fn name_aliases(name: &str) -> Vec<String> {
    if is_deleted_account(name) {
        return Vec::new();
    }

    let mut without_parens = String::new();
    let mut depth = 0usize;
    for ch in name.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => without_parens.push(ch),
            _ => {}
        }
    }

    let mut aliases = Vec::new();
    for raw in without_parens.split_whitespace() {
        let token = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '\'');
        if token.chars().count() < 3
            || !token.chars().any(|c| c.is_alphabetic())
            || ALIAS_STOP_WORDS.contains(&token.to_lowercase().as_str())
        {
            continue;
        }
        aliases.push(token.to_string());
    }
    aliases
}

pub fn parse_custom_words(input: &str) -> Vec<String> {
    input
        .split(|c| c == ',' || c == '\n')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// Group participant names case-insensitively in first-appearance order,
/// assign one `[Participant N]` per group, add aliases/custom words, and build
/// the combined names regex.
pub(super) fn build_participant_map<F>(
    names_in_order: &[String],
    custom_words: &[String],
    build_regex: &F,
) -> Result<ParticipantMap, regex::Error>
where
    F: Fn(&[String]) -> Result<Regex, regex::Error>,
{
    let mut groups: Vec<Vec<String>> = Vec::new();
    let mut group_by_lower: HashMap<String, usize> = HashMap::new();
    for name in names_in_order {
        let key = name.to_lowercase();
        if let Some(&idx) = group_by_lower.get(&key) {
            groups[idx].push(name.clone());
        } else {
            group_by_lower.insert(key, groups.len());
            groups.push(vec![name.clone()]);
        }
    }

    let mut name_map = HashMap::new();
    let mut name_map_lower = HashMap::new();
    let mut full_name_keys = HashSet::new();
    let mut placeholders = Vec::with_capacity(groups.len());
    let mut regex_names = Vec::new();

    for (idx, group) in groups.iter().enumerate() {
        let placeholder = format!("[Participant {}]", idx + 1);
        let canonical = group[0].clone();
        placeholders.push((canonical.clone(), placeholder.clone()));
        for spelling in group {
            let lower = spelling.to_lowercase();
            full_name_keys.insert(lower.clone());
            name_map.insert(spelling.clone(), placeholder.clone());
            name_map_lower.insert(lower, placeholder.clone());
        }
        regex_names.push(canonical);
    }

    let mut alias_owners: HashMap<String, Vec<usize>> = HashMap::new();
    let mut alias_spellings: HashMap<String, String> = HashMap::new();
    for (idx, group) in groups.iter().enumerate() {
        for alias in name_aliases(&group[0]) {
            let lower = alias.to_lowercase();
            if full_name_keys.contains(&lower) {
                continue;
            }
            let owners = alias_owners.entry(lower.clone()).or_default();
            if !owners.contains(&idx) {
                owners.push(idx);
            }
            alias_spellings.entry(lower).or_insert(alias);
        }
    }
    for (lower, owners) in alias_owners {
        let placeholder = if owners.len() == 1 {
            format!("[Participant {}]", owners[0] + 1)
        } else {
            "[NAME]".to_string()
        };
        if let Some(spelling) = alias_spellings.get(&lower) {
            regex_names.push(spelling.clone());
        }
        name_map_lower.insert(lower, placeholder);
    }

    for word in custom_words {
        let word = word.trim();
        if word.is_empty() {
            continue;
        }
        let lower = word.to_lowercase();
        name_map.insert(word.to_string(), "[CUSTOM]".to_string());
        name_map_lower.insert(lower.clone(), "[CUSTOM]".to_string());
        regex_names.push(word.to_string());
    }

    let mut seen = HashSet::new();
    regex_names.retain(|name| seen.insert(name.to_lowercase()));
    let names_re = if regex_names.is_empty() {
        None
    } else {
        regex_names.sort_by(|a, b| b.len().cmp(&a.len()));
        Some(build_regex(&regex_names)?)
    };

    Ok(ParticipantMap {
        names_re,
        name_map,
        name_map_lower,
        placeholders,
    })
}

enum Action<'a> {
    Marker,
    Username,
    AlnumToken,
    Phone,
    Names(&'a HashMap<String, String>),
}

struct Rule<'a> {
    enabled: bool,
    regex: Option<&'a Regex>,
    marker: &'static str,
    placeholder: &'static str,
    action: Action<'a>,
}

fn build_rules<'a>(
    settings: &AnonymizeSettings,
    names_re: &'a Option<Regex>,
    name_map_lower: &'a HashMap<String, String>,
) -> [Rule<'a>; 17] {
    [
        Rule {
            enabled: settings.hide_links,
            regex: Some(&*LINK_RE),
            marker: "\u{E000}",
            placeholder: "[LINK]",
            action: Action::Marker,
        },
        Rule {
            enabled: settings.hide_emails,
            regex: Some(&*EMAIL_RE),
            marker: "\u{E001}",
            placeholder: "[EMAIL]",
            action: Action::Marker,
        },
        Rule {
            enabled: settings.hide_names,
            regex: Some(&*USERNAME_RE),
            marker: "\u{E006}",
            placeholder: "[USERNAME]",
            action: Action::Username,
        },
        Rule {
            enabled: settings.hide_tokens,
            regex: Some(&*TG_BOT_TOKEN_RE),
            marker: "\u{E002}",
            placeholder: "[TOKEN]",
            action: Action::Marker,
        },
        Rule {
            enabled: settings.hide_tokens,
            regex: Some(&*JWT_RE),
            marker: "\u{E002}",
            placeholder: "[TOKEN]",
            action: Action::Marker,
        },
        Rule {
            enabled: settings.hide_tokens,
            regex: Some(&*BEARER_RE),
            marker: "\u{E002}",
            placeholder: "[TOKEN]",
            action: Action::Marker,
        },
        Rule {
            enabled: settings.hide_tokens,
            regex: Some(&*API_KEY_RE),
            marker: "\u{E002}",
            placeholder: "[TOKEN]",
            action: Action::Marker,
        },
        Rule {
            enabled: settings.hide_tokens,
            regex: Some(&*HEX_TOKEN_RE),
            marker: "\u{E002}",
            placeholder: "[TOKEN]",
            action: Action::Marker,
        },
        Rule {
            enabled: settings.hide_tokens,
            regex: Some(&*ALNUM_TOKEN_RE),
            marker: "\u{E002}",
            placeholder: "[TOKEN]",
            action: Action::AlnumToken,
        },
        Rule {
            enabled: settings.hide_cards,
            regex: Some(&*CARD_RE),
            marker: "\u{E003}",
            placeholder: "[CARD]",
            action: Action::Marker,
        },
        Rule {
            enabled: settings.hide_phones,
            regex: Some(&*PHONE_RE),
            marker: "\u{E004}",
            placeholder: "[PHONE]",
            action: Action::Phone,
        },
        Rule {
            enabled: settings.hide_addresses,
            regex: Some(&*ADDR_RU_HOUSE),
            marker: "\u{E005}",
            placeholder: "[ADDRESS]",
            action: Action::Marker,
        },
        Rule {
            enabled: settings.hide_addresses,
            regex: Some(&*ADDR_RU_REVERSE),
            marker: "\u{E005}",
            placeholder: "[ADDRESS]",
            action: Action::Marker,
        },
        Rule {
            enabled: settings.hide_addresses,
            regex: Some(&*ADDR_RU_CAP),
            marker: "\u{E005}",
            placeholder: "[ADDRESS]",
            action: Action::Marker,
        },
        Rule {
            enabled: settings.hide_addresses,
            regex: Some(&*ADDR_RU_LOWER),
            marker: "\u{E005}",
            placeholder: "[ADDRESS]",
            action: Action::Marker,
        },
        Rule {
            enabled: settings.hide_addresses,
            regex: Some(&*ADDR_RU_SHORT),
            marker: "\u{E005}",
            placeholder: "[ADDRESS]",
            action: Action::Marker,
        },
        Rule {
            enabled: settings.hide_names,
            regex: names_re.as_ref(),
            marker: "",
            placeholder: "",
            action: Action::Names(name_map_lower),
        },
    ]
}

fn apply_rule(text: String, rule: &Rule) -> String {
    let Some(re) = rule.regex else {
        return text;
    };
    match &rule.action {
        Action::Marker => re.replace_all(&text, rule.marker).into_owned(),
        Action::Username => re
            .replace_all(&text, |caps: &Captures| {
                let full = caps.get(0).unwrap().as_str();
                let username = caps.get(2).unwrap().as_str();
                let prefix_len = full.find(username).unwrap();
                format!("{}{}", &full[..prefix_len], rule.marker)
            })
            .into_owned(),
        Action::AlnumToken => re
            .replace_all(&text, |caps: &Captures| {
                let matched = caps.get(0).unwrap().as_str();
                if matched.len() >= 24
                    && matched.chars().any(|c| c.is_ascii_digit())
                    && matched.chars().any(|c| c.is_ascii_uppercase())
                    && matched.chars().any(|c| c.is_ascii_lowercase())
                {
                    rule.marker.to_string()
                } else {
                    matched.to_string()
                }
            })
            .into_owned(),
        Action::Phone => re
            .replace_all(&text, |caps: &Captures| {
                let full = caps.get(0).unwrap().as_str();
                let phone = caps.get(1).unwrap().as_str();
                let prefix_len = full.find(phone).unwrap();
                format!(
                    "{}{}{}",
                    &full[..prefix_len],
                    rule.marker,
                    &full[prefix_len + phone.len()..]
                )
            })
            .into_owned(),
        Action::Names(map) => re
            .replace_all(&text, |caps: &Captures| {
                let Some(matched) = caps.get(1) else {
                    return caps.get(0).unwrap().as_str().to_string();
                };
                map.get(&matched.as_str().to_lowercase())
                    .cloned()
                    .unwrap_or_else(|| matched.as_str().to_string())
            })
            .into_owned(),
    }
}

/// Apply all enabled redactions to a single message string.
pub(super) fn redact(
    mut text: String,
    settings: &AnonymizeSettings,
    names_re: &Option<Regex>,
    name_map_lower: &HashMap<String, String>,
) -> String {
    let rules = build_rules(settings, names_re, name_map_lower);
    for rule in &rules {
        if rule.enabled && rule.regex.is_some() {
            text = apply_rule(text, rule);
        }
    }
    for rule in &rules {
        if rule.enabled && !rule.marker.is_empty() {
            text = text.replace(rule.marker, rule.placeholder);
        }
    }
    text
}

