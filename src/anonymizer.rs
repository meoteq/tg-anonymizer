use std::path::PathBuf;
use std::collections::{HashSet, HashMap};
use std::fs::File;
use std::io::{Write, BufWriter};
use std::sync::mpsc::Sender;
use scraper::{Html, Selector};
use once_cell::sync::Lazy;
use regex::Regex;

// --- Progress message for thread communication ---
pub enum ProgressMessage {
    Log(String),
    Progress(f32),
    Status(String),
    Finished(usize, PathBuf), // (file count, output path)
    Error(String),
}

// --- Settings structure for optional anonymization ---
#[derive(Clone, Copy)]
pub struct AnonymizeSettings {
    pub hide_names: bool,
    pub hide_phones: bool,
    pub hide_emails: bool,
    pub hide_links: bool,
    pub hide_cards: bool,
    pub hide_addresses: bool,
    pub hide_tokens: bool,
}

// ─────────────────────────────────────────────────────────────────────────────
// REGEXES
// ─────────────────────────────────────────────────────────────────────────────

// Credit / debit card numbers: 4-4-4-4 with or without separators, and Amex 4-6-5.
static CARD_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?x)
        \b(?:
          (?:\d{4}[\s\-.]){3}\d{4}       # 4-4-4-4 with separators
          |
          \d{16}                         # 16 digits with no separators
          |
          3[47]\d{2}[\s\-.]?\d{6}[\s\-.]?\d{5}  # Amex 4-6-5 with optional separators
        )\b",
    )
    .unwrap()
});

// Phone numbers — international & local formats
// Requires minimum 7 total digits and a plausible phone structure
// Covers: +7 (999) 123-45-67, 8-800-555-3535, (123) 456-7890, 89991234567, +79991234567
//
// NOTE: because the `regex` crate has no lookaround, boundaries are matched as
// consumed characters (group 1 is the actual phone digits, prefix/suffix are the
// boundary chars). This means two phone numbers written back-to-back separated
// by exactly one non-digit character (e.g. "89991234567,89997654321") may only
// have the first one fully matched, since the separator gets consumed as the
// first match's suffix and is then unavailable as the second match's prefix.
// Acceptable tradeoff for chat exports; rare in practice.
static PHONE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?x)
        (?:^|[^0-9])
        (
          \+?[1-9]\d{0,2}[\s\-.]?\(?\d{3}\)?[\s\-.]+\d{3}[\s\-.]?\d{2}[\s\-.]?\d{2}  # structured format with separators
          |
          \+[1-9]\d{0,2}[\s\-.]?\(?\d{2,4}\)?[\s\-.]\d{2,4}[\s\-.]\d{2,4}(?:[\s\-.]\d{2,4})?  # international with variable grouping (e.g. +44 20 7946 0958)
          |
          \(\d{2,4}\)[\s\-.]?\d{3}[\s\-.]?\d{2,4}(?:[\s\-.]\d{2,4})?  # leading area code in parentheses without country code (e.g. (123) 456-7890)
          |
          \d{3}[\s\-.]\d{3}[\s\-.]\d{4}  # local 3-3-4 with separators (e.g. 123-456-7890)
          |
          \d{10}  # raw 10-digit local number (may also match some 10-digit ids/timestamps)
          |
          \+[1-9]\d{0,2}\d{7,10}  # international format, raw digits (e.g. +79991234567)
          |
          [78]9\d{9}  # Russian mobile format, raw digits (e.g. 89991234567, 79991234567)
        )
        (?:$|[^0-9])
        "
    )
    .unwrap()
});

// E-mail addresses (RFC 5321 simplified)
static EMAIL_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}\b").unwrap()
});

// @username mentions (tied to the "Participant Names" toggle). The leading
// boundary is consumed because the `regex` crate has no lookbehind: group 1
// is the boundary character (or start of text), group 2 is the username.
static USERNAME_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(^|[^\w@])(@[A-Za-z0-9_]{3,32})\b").unwrap()
});

// Web links — http/https/ftp + bare t.me / vk.com etc. without protocol
static LINK_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(?:https?://|ftp://|www\.)\S+|(?:t\.me|vk\.com|discord\.gg|instagram\.com|twitter\.com|x\.com|youtube\.com|youtu\.be)/\S*",
    )
    .unwrap()
});

// ─── Address patterns ───────────────────────────────────────────────────────
// Russian: ул./улица, пр/проспект, пер/переулок, бульвар, шоссе, наб., etc.
static ADDR_RU: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?iu)\b(ул|улица|пр-?т?|проспект|пер|переулок|б-р|бульвар|шоссе|наб|набережная|пл|площадь|туп|тупик)\.?\s+[А-Яа-яёЁ0-9][\wА-Яа-яёЁ\s]{0,40}(?:,\s*(?:д|дом)\.?\s*\d+[а-яА-Я]?)?(?:,\s*(?:кв|квартира|оф|офис)\.?\s*\d+)?\b"
    )
    .unwrap()
});
// "д. 12, кв. 5" without a street name
static ADDR_RU_SHORT: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?iu)\b(д|дом)\.?\s*\d+[а-яА-Я]?[,\s]+(кв|квартира|оф|офис)\.?\s*\d+\b").unwrap()
});

// ─── Token / API key patterns ────────────────────────────────────────────────
// Telegram bot tokens:  123456789:ABCDEFGxxxxxxxxxxxxxxxxxxxxxxx
static TG_BOT_TOKEN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b\d{8,12}:[A-Za-z0-9_\-]{30,60}\b").unwrap()
});
// Generic high-entropy hex tokens. Minimum raised to 40 chars (SHA1+) rather
// than 32 (MD5-length) to cut down on false positives against Telegram
// message/file ids and other incidental 32-char hex strings that show up in
// ordinary chat content but aren't secrets.
static HEX_TOKEN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b[A-Fa-f0-9]{40,}\b").unwrap()
});
// Common API key patterns: sk-*, ghp_*, ya_*, AIza*, AKIA* etc.
static API_KEY_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(?:sk-[A-Za-z0-9]{20,}|ghp_[A-Za-z0-9]{36}|ghs_[A-Za-z0-9]{36}|ya_[A-Za-z0-9_\-]{30,}|AIza[A-Za-z0-9_\-]{35}|AKIA[A-Z0-9]{16}|xoxb-[A-Za-z0-9\-]+|xoxp-[A-Za-z0-9\-]+)\b",
    )
    .unwrap()
});
// Bearer tokens inside text (e.g. "Bearer eyJhb...")
static BEARER_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9\-_=+/]{20,}\b").unwrap()
});
// High-entropy alphanumeric tokens (20+ chars mixing letters and digits).
// Actual redaction additionally requires len >= 24 and a mix of upper/lower/
// digit (see `redact`), which keeps this from firing on ordinary long words,
// usernames, or hashtags.
static ALNUM_TOKEN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b[A-Za-z0-9]{20,}\b").unwrap()
});

// ─────────────────────────────────────────────────────────────────────────────
// HTML HELPERS
// ─────────────────────────────────────────────────────────────────────────────

/// Recursive HTML text extractor — replaces <br> with newlines.
pub fn extract_text(element: scraper::ElementRef) -> String {
    let mut text = String::new();
    traverse(*element, &mut text);
    text.trim().to_string()
}

fn traverse(node: ego_tree::NodeRef<'_, scraper::node::Node>, text: &mut String) {
    use scraper::node::Node;
    match node.value() {
        Node::Text(t) => {
            text.push_str(&t.text);
        }
        Node::Element(e) => {
            let name = e.name();
            if name == "br" {
                text.push('\n');
            } else {
                for child in node.children() {
                    traverse(child, text);
                }
            }
        }
        _ => {
            for child in node.children() {
                traverse(child, text);
            }
        }
    }
}

/// Extract numeric suffix from filename for natural sorting.
/// E.g. "messages.html" -> 0, "messages2.html" -> 2, "messages14.html" -> 14
fn natural_file_index(path: &PathBuf) -> u64 {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let digits: String = stem
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    digits.parse().unwrap_or(0)
}

/// Extract only direct (non-nested) text from an element — avoids picking up
/// timestamps or dates that Telegram puts inside child spans of from_name.
fn direct_text(element: scraper::ElementRef) -> String {
    use scraper::node::Node;
    let mut result = String::new();
    for child in element.children() {
        if let Node::Text(t) = child.value() {
            result.push_str(&t.text);
        }
    }
    result.trim().to_string()
}

// ─────────────────────────────────────────────────────────────────────────────
// IN-MEMORY REPRESENTATION (built during the single HTML-parsing pass)
// ─────────────────────────────────────────────────────────────────────────────

enum MessageBody {
    Text(String),
    Media,
}

/// One HTML `div.message.default` element can carry a sender-name update
/// and/or a message body. Both are captured here so the second (in-memory)
/// pass can reproduce the exact same "carry current sender forward" logic
/// the original single-pass version used, without touching the disk again.
struct RawEntry {
    sender_update: Option<String>,
    body: Option<MessageBody>,
}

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
fn build_names_regex(names: &[String]) -> Result<Regex, regex::Error> {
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

struct ParticipantMap {
    names_re: Option<Regex>,
    name_map: HashMap<String, String>,
    name_map_lower: HashMap<String, String>,
    placeholders: Vec<(String, String)>,
}

impl ParticipantMap {
    fn empty() -> Self {
        Self {
            names_re: None,
            name_map: HashMap::new(),
            name_map_lower: HashMap::new(),
            placeholders: Vec::new(),
        }
    }
}

/// Group participant names case-insensitively in first-appearance order,
/// assign one `[Participant N]` per group, and build the combined names regex.
fn build_participant_map<F>(
    names_in_order: &[String],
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
    let mut placeholders = Vec::with_capacity(groups.len());
    let mut regex_names = Vec::with_capacity(groups.len());

    for (idx, group) in groups.iter().enumerate() {
        let placeholder = format!("[Participant {}]", idx + 1);
        let canonical = group[0].clone();
        placeholders.push((canonical.clone(), placeholder.clone()));
        for spelling in group {
            name_map.insert(spelling.clone(), placeholder.clone());
            name_map_lower.insert(spelling.to_lowercase(), placeholder.clone());
        }
        regex_names.push(canonical);
    }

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

// Internal markers used while a single message is being cleaned. They are
// single private-use Unicode characters, so the names regex (which runs last)
// cannot match words inside an already-inserted placeholder such as [CARD].
const PH_LINK: &str = "\u{E000}";
const PH_EMAIL: &str = "\u{E001}";
const PH_USERNAME: &str = "\u{E006}";
const PH_TOKEN: &str = "\u{E002}";
const PH_CARD: &str = "\u{E003}";
const PH_PHONE: &str = "\u{E004}";
const PH_ADDRESS: &str = "\u{E005}";

// ─────────────────────────────────────────────────────────────────────────────
// PROCESSING
// ─────────────────────────────────────────────────────────────────────────────

/// Apply all enabled redactions to a single message string.
fn redact(mut text: String, settings: &AnonymizeSettings, names_re: &Option<Regex>, name_map_lower: &HashMap<String, String>) -> String {
    // 1. Replace links and emails first to avoid matching tokens/codes inside URLs
    if settings.hide_links {
        text = LINK_RE.replace_all(&text, PH_LINK).into_owned();
    }
    if settings.hide_emails {
        text = EMAIL_RE.replace_all(&text, PH_EMAIL).into_owned();
    }

    // 2. Hide @username mentions (part of the "Participant Names" toggle)
    if settings.hide_names {
        text = USERNAME_RE.replace_all(&text, |caps: &regex::Captures| {
            let full_match = caps.get(0).unwrap().as_str();
            let username_match = caps.get(2).unwrap().as_str();
            let prefix_len = full_match.find(username_match).unwrap();
            let prefix = &full_match[..prefix_len];
            format!("{}{}", prefix, PH_USERNAME)
        }).into_owned();
    }

    // 3. Hide tokens
    if settings.hide_tokens {
        text = TG_BOT_TOKEN_RE.replace_all(&text, PH_TOKEN).into_owned();
        text = BEARER_RE.replace_all(&text, PH_TOKEN).into_owned();
        text = API_KEY_RE.replace_all(&text, PH_TOKEN).into_owned();
        text = HEX_TOKEN_RE.replace_all(&text, PH_TOKEN).into_owned();
        text = ALNUM_TOKEN_RE.replace_all(&text, |caps: &regex::Captures| {
            let matched = caps.get(0).unwrap().as_str();
            // Stricter token validation: length >= 24, contains mixed case and digits
            if matched.len() >= 24 {
                let has_digit = matched.chars().any(|c| c.is_ascii_digit());
                let has_upper = matched.chars().any(|c| c.is_ascii_uppercase());
                let has_lower = matched.chars().any(|c| c.is_ascii_lowercase());
                if has_digit && has_upper && has_lower {
                    return PH_TOKEN.to_string();
                }
            }
            matched.to_string()
        }).into_owned();
    }

    // 4. Hide cards
    if settings.hide_cards {
        text = CARD_RE.replace_all(&text, PH_CARD).into_owned();
    }

    // 5. Hide phones (preserving boundary characters)
    if settings.hide_phones {
        text = PHONE_RE.replace_all(&text, |caps: &regex::Captures| {
            let full_match = caps.get(0).unwrap().as_str();
            let phone_match = caps.get(1).unwrap().as_str();
            let prefix_len = full_match.find(phone_match).unwrap();
            let prefix = &full_match[..prefix_len];
            let suffix = &full_match[prefix_len + phone_match.len()..];
            format!("{}{}{}", prefix, PH_PHONE, suffix)
        }).into_owned();
    }

    // 6. Hide addresses
    if settings.hide_addresses {
        text = ADDR_RU.replace_all(&text, PH_ADDRESS).into_owned();
        text = ADDR_RU_SHORT.replace_all(&text, PH_ADDRESS).into_owned();
    }

    // 7. Hide names
    if settings.hide_names {
        if let Some(re) = names_re {
            text = re
                .replace_all(&text, |caps: &regex::Captures| {
                    if let Some(matched) = caps.get(1) {
                        let key = matched.as_str().to_lowercase();
                        name_map_lower
                            .get(&key)
                            .cloned()
                            .unwrap_or_else(|| matched.as_str().to_string())
                    } else {
                        caps.get(0).unwrap().as_str().to_string()
                    }
                })
                .into_owned();
        }
    }

    // 8. Turn internal markers into visible placeholders.
    for (marker, placeholder) in [
        (PH_LINK, "[LINK]"),
        (PH_EMAIL, "[EMAIL]"),
        (PH_USERNAME, "[USERNAME]"),
        (PH_TOKEN, "[TOKEN]"),
        (PH_CARD, "[CARD]"),
        (PH_PHONE, "[PHONE]"),
        (PH_ADDRESS, "[ADDRESS]"),
    ] {
        text = text.replace(marker, placeholder);
    }
    text
}

// ─────────────────────────────────────────────────────────────────────────────
// MAIN ENTRY POINT
// ─────────────────────────────────────────────────────────────────────────────

pub fn run_processing(
    files: Vec<PathBuf>,
    output_path: PathBuf,
    settings: AnonymizeSettings,
    tx: Sender<ProgressMessage>,
) {
    run_processing_with(files, output_path, settings, tx, build_names_regex);
}

fn run_processing_with<F>(
    files: Vec<PathBuf>,
    output_path: PathBuf,
    settings: AnonymizeSettings,
    tx: Sender<ProgressMessage>,
    build_names: F,
) where
    F: Fn(&[String]) -> Result<Regex, regex::Error>,
{
    let log = |msg: String| {
        let _ = tx.send(ProgressMessage::Log(msg));
    };

    let status = |msg: String| {
        let _ = tx.send(ProgressMessage::Status(msg));
    };

    // Sort files in natural order: messages.html (0), messages2.html (2), ... messages14.html (14)
    let mut files = files;
    files.sort_by_key(|p| natural_file_index(p));
    log(format!(
        "Files sorted in natural order: {}",
        files
            .iter()
            .map(|p| p.file_name().unwrap_or_default().to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    ));

    let message_selector = Selector::parse("div.message.default").unwrap();
    let from_name_selector = Selector::parse("div.from_name").unwrap();
    let text_selector = Selector::parse("div.text").unwrap();
    let media_selector = Selector::parse("div.media_wrap").unwrap();

    let mut names_in_order: Vec<String> = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut raw_entries: Vec<RawEntry> = Vec::new();

    // ── Single pass: read + parse every file once, extract everything we
    // need (sender updates, message bodies, unique names) into memory. This
    // replaces the old two-pass approach (scan names, then re-read/re-parse
    // every file to write output) with one disk read and one HTML parse per
    // file, at the cost of holding extracted text in memory for the run.
    status("Step 1/2: Reading & extracting messages...".to_string());
    log("Phase 1: Parsing files and extracting messages...".to_string());

    for (idx, file_path) in files.iter().enumerate() {
        let file_name = file_path.file_name().unwrap_or_default().to_string_lossy();
        log(format!(
            "Parsing: {} ({}/{})",
            file_name,
            idx + 1,
            files.len()
        ));

        let html_content = match std::fs::read_to_string(file_path) {
            Ok(content) => content,
            Err(err) => {
                let _ = tx.send(ProgressMessage::Error(format!(
                    "Failed to read {}: {}",
                    file_name, err
                )));
                return;
            }
        };

        let document = Html::parse_document(&html_content);
        let msg_count = document.select(&message_selector).count();
        log(format!("  -> Found {} messages in {}", msg_count, file_name));

        for msg_element in document.select(&message_selector) {
            // Sender name (direct text only — avoids nested date spans)
            let sender_update = msg_element
                .select(&from_name_selector)
                .next()
                .map(direct_text)
                .filter(|s| !s.is_empty());

            if let Some(name) = &sender_update {
                if settings.hide_names && seen_names.insert(name.clone()) {
                    names_in_order.push(name.clone());
                }
            }

            // Message body: text takes priority, then media, then nothing
            let body = if let Some(text_element) = msg_element.select(&text_selector).next() {
                let raw = extract_text(text_element);
                if !raw.is_empty() {
                    Some(MessageBody::Text(raw))
                } else {
                    None
                }
            } else if msg_element.select(&media_selector).next().is_some() {
                Some(MessageBody::Media)
            } else {
                None
            };

            if sender_update.is_some() || body.is_some() {
                raw_entries.push(RawEntry { sender_update, body });
            }
        }

        // Extraction phase progress: 0% -> 85%
        let extract_progress = 0.85 * ((idx + 1) as f32 / files.len() as f32);
        let _ = tx.send(ProgressMessage::Progress(extract_progress));
    }

    let participant_map = if settings.hide_names {
        match build_participant_map(&names_in_order, &build_names) {
            Ok(map) => {
                log(format!(
                    "Sender scan complete. Found {} participants.",
                    map.placeholders.len()
                ));
                for (name, placeholder) in &map.placeholders {
                    log(format!("Participant: \"{}\" -> {}", name, placeholder));
                }
                map
            }
            Err(err) => {
                let _ = tx.send(ProgressMessage::Error(format!(
                    "Failed to compile combined names regex: {}",
                    err
                )));
                return;
            }
        }
    } else {
        log("Name anonymization is disabled.".to_string());
        ParticipantMap::empty()
    };

    status("Step 2/2: Anonymizing & saving...".to_string());
    log(format!(
        "Phase 2: Redacting and writing {} entries...",
        raw_entries.len()
    ));

    // Create the output file with BufWriter
    let file = match File::create(&output_path) {
        Ok(f) => f,
        Err(err) => {
            let _ = tx.send(ProgressMessage::Error(format!(
                "Failed to create output file: {}",
                err
            )));
            return;
        }
    };
    let mut out_file = BufWriter::new(file);

    let mut current_sender = String::new();
    let total_entries = raw_entries.len().max(1);

    // ── Phase 2: redact & write, entirely from memory (no disk re-reads) ────
    for (idx, entry) in raw_entries.into_iter().enumerate() {
        if let Some(name) = entry.sender_update {
            current_sender = if settings.hide_names {
                participant_map.name_map.get(&name).cloned().unwrap_or(name)
            } else {
                // Names are not hidden, but other enabled rules (phones,
                // emails, links, ...) still must apply to the sender line.
                redact(name, &settings, &None, &participant_map.name_map_lower)
            };
        }

        if let Some(body) = entry.body {
            let text = match body {
                MessageBody::Text(raw) => redact(
                    raw,
                    &settings,
                    &participant_map.names_re,
                    &participant_map.name_map_lower,
                ),
                MessageBody::Media => "[MEDIA]".to_string(),
            };
            let sender = if current_sender.is_empty() {
                "[Unknown]"
            } else {
                &current_sender
            };
            if let Err(err) = writeln!(out_file, "**{}**: {}\n", sender, text) {
                let _ = tx.send(ProgressMessage::Error(format!(
                    "Error writing to file: {}",
                    err
                )));
                return;
            }
        }

        // Writing phase progress: 85% -> 100%
        if idx % 200 == 0 || idx + 1 == total_entries {
            let write_progress = 0.85 + 0.15 * ((idx + 1) as f32 / total_entries as f32);
            let _ = tx.send(ProgressMessage::Progress(write_progress));
        }
    }

    // Flush BufWriter to ensure all data is written to disk
    if let Err(err) = out_file.flush() {
        let _ = tx.send(ProgressMessage::Error(format!(
            "Failed to flush output file: {}",
            err
        )));
        return;
    }

    log("All files processed successfully!".to_string());
    let _ = tx.send(ProgressMessage::Finished(files.len(), output_path));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let mut path = std::env::temp_dir();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        path.push(format!(
            "tg-anonymizer-test-{}-{}-{}",
            label,
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn html_with_messages(messages: &[(&str, &str)]) -> String {
        let mut html = String::from("<html><body>");
        for (sender, text) in messages {
            html.push_str(&format!(
                r#"<div class="message default clearfix"><div class="from_name">{sender}</div><div class="text">{text}</div></div>"#
            ));
        }
        html.push_str("</body></html>");
        html
    }

    fn run_and_collect(
        files: Vec<PathBuf>,
        output_path: PathBuf,
        settings: AnonymizeSettings,
    ) -> Vec<ProgressMessage> {
        let (tx, rx) = mpsc::channel();
        run_processing(files, output_path, settings, tx);
        rx.try_iter().collect()
    }

    fn all_enabled() -> AnonymizeSettings {
        AnonymizeSettings {
            hide_names: true,
            hide_phones: true,
            hide_emails: true,
            hide_links: true,
            hide_cards: true,
            hide_addresses: true,
            hide_tokens: true,
        }
    }

    fn redact_all(text: &str) -> String {
        redact(
            text.to_string(),
            &all_enabled(),
            &None,
            &HashMap::new(),
        )
    }

    fn redact_with_names(text: &str, names: &[&str]) -> String {
        let mut names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        names.sort_by(|a, b| b.len().cmp(&a.len()));
        let names_re = build_names_regex(&names).unwrap();
        let mut name_map_lower = HashMap::new();
        for (idx, name) in names.iter().enumerate() {
            name_map_lower.insert(name.to_lowercase(), format!("[Participant {}]", idx + 1));
        }
        redact(
            text.to_string(),
            &all_enabled(),
            &Some(names_re),
            &name_map_lower,
        )
    }

    #[test]
    fn redact_plain_text_is_unchanged() {
        assert_eq!(redact_all("hello world"), "hello world");
    }

    #[test]
    fn names_with_non_word_edges_are_redacted() {
        assert_eq!(
            redact_with_names("привет 🐱 Alex!", &["🐱 Alex"]),
            "привет [Participant 1]!"
        );
        assert_eq!(
            redact_with_names("привет Alex 🐱!", &["Alex 🐱"]),
            "привет [Participant 1]!"
        );
        assert_eq!(
            redact_with_names("hi ~Alex there", &["~Alex"]),
            "hi [Participant 1] there"
        );
        assert_eq!(
            redact_with_names("hi John (work)!", &["John (work)"]),
            "hi [Participant 1]!"
        );
    }

    #[test]
    fn names_prefer_longest_match() {
        assert_eq!(
            redact_with_names("John Doe and John", &["John", "John Doe"]),
            "[Participant 1] and [Participant 2]"
        );
    }

    #[test]
    fn name_does_not_match_inside_word() {
        assert_eq!(
            redact_with_names("Alexander said hi", &["Alex"]),
            "Alexander said hi"
        );
    }

    #[test]
    fn names_match_case_insensitively() {
        assert_eq!(
            redact_with_names("hi ALEX", &["Alex"]),
            "hi [Participant 1]"
        );
    }

    #[test]
    fn phones_are_redacted() {
        let phones = [
            "+7 (999) 123-45-67",
            "8-800-555-3535",
            "(123) 456-7890",
            "89991234567",
            "+79991234567",
            "8 (999) 123-45-67",
            "8-999-123-45-67",
            "+1 415 555 2671",
            "8 800 555 35 35",
            "8-800-555-35-35",
            "123-456-7890",
            "123 456 7890",
            "1234567890",
            "+44 20 7946 0958",
            "+1 (415) 555-2671",
            "(999) 123-45-67",
            "(123)456-7890",
            "123.456.7890",
        ];
        for phone in phones {
            assert_eq!(
                redact_all(phone),
                "[PHONE]",
                "phone alone should be redacted: {phone}"
            );
            assert_eq!(
                redact_all(&format!("звони {}!", phone)),
                "звони [PHONE]!",
                "phone with surrounding punctuation should be redacted: {phone}"
            );
        }
    }

    #[test]
    fn dates_and_small_numbers_are_not_phones() {
        for text in [
            "2024-12-30",
            "30.12.2024 12:34",
            "12345",
            "123456",
            "order 12345678",
            "price 1.234,56",
            "version 1.2.3.4",
        ] {
            assert_eq!(redact_all(text), text, "should not be treated as phone: {text}");
        }
    }

    #[test]
    fn two_phones_separated_by_comma_and_space_are_redacted() {
        assert_eq!(
            redact_all("89991234567, 89997654321"),
            "[PHONE], [PHONE]"
        );
    }

    #[test]
    fn cards_are_redacted() {
        let cards = [
            "4111 1111 1111 1111",
            "4111-1111-1111-1111",
            "4111.1111.1111.1111",
            "4111111111111111",
            "3782 822463 10005",
            "3782-822463-10005",
            "378282246310005",
        ];
        for card in cards {
            assert_eq!(
                redact_all(card),
                "[CARD]",
                "card alone should be redacted: {card}"
            );
            assert_eq!(
                redact_all(&format!("card {} ok", card)),
                "card [CARD] ok",
                "card inside text should be redacted: {card}"
            );
        }
    }

    #[test]
    fn short_numbers_and_dates_are_not_cards() {
        for text in [
            "1234",
            "1234 5678 9012",
            "order 123456789012",
            "2024-12-30",
            "30.12.2024 12:34",
        ] {
            assert_eq!(redact_all(text), text, "should not be treated as card: {text}");
        }
    }

    #[test]
    fn sender_name_is_redacted_with_other_rules_when_names_disabled() {
        let dir = unique_temp_dir("sender");
        let input = dir.join("messages.html");
        let output = dir.join("out.md");
        std::fs::write(
            &input,
            html_with_messages(&[("Иван 89991234567", "привет")]),
        )
        .unwrap();

        let mut settings = all_enabled();
        settings.hide_names = false;

        let messages = run_and_collect(vec![input], output.clone(), settings);
        assert!(messages
            .iter()
            .any(|m| matches!(m, ProgressMessage::Finished(..))));

        let content = std::fs::read_to_string(&output).unwrap();
        assert!(content.contains("**Иван [PHONE]**: привет"));
        assert!(!content.contains("89991234567"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn processing_reports_error_when_names_regex_fails() {
        let dir = unique_temp_dir("regex-error");
        let input = dir.join("messages.html");
        let output = dir.join("out.md");
        std::fs::write(&input, html_with_messages(&[("Alice", "hi")])).unwrap();

        let (tx, rx) = mpsc::channel();
        run_processing_with(
            vec![input],
            output.clone(),
            all_enabled(),
            tx,
            |_names: &[String]| -> Result<Regex, regex::Error> {
                Err(regex::Error::CompiledTooBig(1))
            },
        );

        let messages: Vec<ProgressMessage> = rx.try_iter().collect();
        assert!(messages.iter().any(|m| matches!(
            m,
            ProgressMessage::Error(e) if e.contains("Failed to compile combined names regex")
        )));
        assert!(!messages
            .iter()
            .any(|m| matches!(m, ProgressMessage::Finished(..))));
        assert!(
            !output.exists(),
            "output file must not be created on failure"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_do_not_corrupt_redaction_placeholders() {
        let cases = [
            ("Card", "number 4111 1111 1111 1111", "number [CARD]"),
            ("Phone", "call +7 (999) 123-45-67", "call [PHONE]"),
            ("Link", "see https://example.com", "see [LINK]"),
            ("Email", "mail a@b.com", "mail [EMAIL]"),
            (
                "Token",
                "key Bearer abcdefghijklmnopqrstuvwxyz1234",
                "key [TOKEN]",
            ),
            (
                "Address",
                "адрес ул. Ленина, д. 5, кв. 3",
                "адрес [ADDRESS]",
            ),
            ("Username", "пиши @alice_dev", "пиши [USERNAME]"),
        ];
        for (name, text, expected) in cases {
            assert_eq!(redact_with_names(text, &[name]), expected);
        }
    }

    #[test]
    fn names_differing_only_by_case_share_placeholder() {
        let names = vec!["Alex".to_string(), "alex".to_string(), "Bob".to_string()];
        let map = build_participant_map(&names, &build_names_regex).unwrap();

        assert_eq!(map.placeholders.len(), 2);
        assert_eq!(map.name_map["Alex"], "[Participant 1]");
        assert_eq!(map.name_map["alex"], "[Participant 1]");
        assert_eq!(map.name_map["Bob"], "[Participant 2]");
        assert_eq!(map.name_map_lower["alex"], "[Participant 1]");
        assert_eq!(map.name_map_lower["bob"], "[Participant 2]");

        let out = redact(
            "Alex and alex and ALEX and Bob".to_string(),
            &all_enabled(),
            &map.names_re,
            &map.name_map_lower,
        );
        assert_eq!(
            out,
            "[Participant 1] and [Participant 1] and [Participant 1] and [Participant 2]"
        );
    }

    #[test]
    fn participant_numbering_is_deterministic_across_runs() {
        let dir = unique_temp_dir("deterministic");
        let input = dir.join("messages.html");
        let html = html_with_messages(&[("Bob", "hi"), ("Alex", "hello")]);
        std::fs::write(&input, &html).unwrap();

        let out1 = dir.join("out1.md");
        let out2 = dir.join("out2.md");
        let messages1 = run_and_collect(vec![input.clone()], out1.clone(), all_enabled());
        let messages2 = run_and_collect(vec![input], out2.clone(), all_enabled());
        assert!(messages1
            .iter()
            .any(|m| matches!(m, ProgressMessage::Finished(..))));
        assert!(messages2
            .iter()
            .any(|m| matches!(m, ProgressMessage::Finished(..))));

        let content1 = std::fs::read_to_string(&out1).unwrap();
        let content2 = std::fs::read_to_string(&out2).unwrap();
        assert_eq!(content1, content2);
        assert!(content1.contains("**[Participant 1]**: hi"));
        assert!(content1.contains("**[Participant 2]**: hello"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn usernames_are_redacted_only_when_names_enabled() {
        assert_eq!(redact_all("напиши @alice_dev"), "напиши [USERNAME]");
        assert_eq!(
            redact_all("@alice_dev, @bob"),
            "[USERNAME], [USERNAME]"
        );
        assert_eq!(redact_all("@username"), "[USERNAME]");

        // Email local part before @ must not be treated as a username when
        // email redaction is turned off.
        let mut no_emails = all_enabled();
        no_emails.hide_emails = false;
        assert_eq!(
            redact(
                "mail@example.com".to_string(),
                &no_emails,
                &None,
                &HashMap::new(),
            ),
            "mail@example.com"
        );

        let mut no_names = all_enabled();
        no_names.hide_names = false;
        assert_eq!(
            redact(
                "напиши @alice_dev".to_string(),
                &no_names,
                &None,
                &HashMap::new(),
            ),
            "напиши @alice_dev"
        );
    }

    #[test]
    fn run_processing_end_to_end() {
        let dir = unique_temp_dir("e2e");
        let file1 = dir.join("messages.html");
        let file2 = dir.join("messages2.html");
        let output = dir.join("out.md");

        let html1 = r##"<html><body>
<div class="message default clearfix">
  <div class="from_name">Анна</div>
  <div class="text">Привет, +7 (999) 123-45-67</div>
</div>
<div class="message default clearfix">
  <div class="from_name">Борис</div>
  <div class="media_wrap clearfix">
    <a class="photo_wrap"><img class="photo" src="photo.jpg"/></a>
  </div>
</div>
<div class="message default clearfix">
  <div class="reply_to details">
    In reply to <a href="#go_to_message1">this message</a>
  </div>
  <div class="text">продолжение от Бориса https://example.com</div>
</div>
<div class="message default clearfix">
  <div class="from_name">Анна</div>
  <div class="text">Анна упомянута</div>
</div>
</body></html>"##;

        let html2 = r##"<html><body>
<div class="message default clearfix">
  <div class="from_name">Анна</div>
  <div class="text">второй файл</div>
</div>
<div class="message default clearfix">
  <div class="text">ещё одно сообщение</div>
</div>
</body></html>"##;

        std::fs::write(&file1, html1).unwrap();
        std::fs::write(&file2, html2).unwrap();

        // Pass files in reverse order: natural sorting must put messages.html first.
        let messages = run_and_collect(vec![file2, file1], output.clone(), all_enabled());
        assert!(messages.iter().any(
            |m| matches!(m, ProgressMessage::Finished(2, p) if p == &output)
        ));

        let content = std::fs::read_to_string(&output).unwrap();
        let expected = concat!(
            "**[Participant 1]**: Привет, [PHONE]\n\n",
            "**[Participant 2]**: [MEDIA]\n\n",
            "**[Participant 2]**: продолжение от Бориса [LINK]\n\n",
            "**[Participant 1]**: [Participant 1] упомянута\n\n",
            "**[Participant 1]**: второй файл\n\n",
            "**[Participant 1]**: ещё одно сообщение\n\n",
        );
        assert_eq!(content, expected);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
