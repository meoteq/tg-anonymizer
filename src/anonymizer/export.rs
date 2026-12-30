use std::collections::HashSet;
use std::fs::File;
use std::io::{Write, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use regex::Regex;
use scraper::{Html, Selector};
use super::{AnonymizeSettings, ProgressMessage};
use super::redact::{build_participant_map, redact, ParticipantMap};

/// Recursive HTML text extractor — replaces <br> with newlines.
pub(super) fn extract_text(element: scraper::ElementRef) -> String {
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

/// Whether an element is nested inside a forwarded block or a reply quote.
fn is_meta_from_name(element: scraper::ElementRef) -> bool {
    element
        .ancestors()
        .filter_map(scraper::ElementRef::wrap)
        .any(|ancestor| {
            ancestor
                .value()
                .classes()
                .any(|c| c == "forwarded" || c == "reply_to")
        })
}

fn is_forwarded_from_name(element: scraper::ElementRef) -> bool {
    element
        .ancestors()
        .filter_map(scraper::ElementRef::wrap)
        .any(|ancestor| ancestor.value().classes().any(|c| c == "forwarded"))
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
    forwarded_from: Option<String>,
}


fn temp_output_path(output_path: &Path) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let file_name = output_path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    output_path.with_file_name(format!(
        ".{}.tmp-{}-{}",
        file_name,
        std::process::id(),
        nanos
    ))
}

pub(super) fn write_output_atomically<F>(output_path: &Path, write: F) -> Result<(), String>
where
    F: FnOnce(&mut BufWriter<File>) -> Result<(), String>,
{
    let temp_path = temp_output_path(output_path);
    let result = (|| -> Result<(), String> {
        let file = File::create(&temp_path)
            .map_err(|err| format!("Failed to create output file: {}", err))?;
        let mut out_file = BufWriter::new(file);
        write(&mut out_file)?;
        out_file
            .flush()
            .map_err(|err| format!("Failed to flush output file: {}", err))?;
        out_file
            .get_ref()
            .sync_all()
            .map_err(|err| format!("Failed to sync output file: {}", err))?;
        drop(out_file);
        std::fs::rename(&temp_path, output_path)
            .map_err(|err| format!("Failed to replace output file: {}", err))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    result
}

pub(super) fn run_processing_with<F>(
    files: Vec<PathBuf>,
    output_path: PathBuf,
    settings: AnonymizeSettings,
    custom_words: Vec<String>,
    tx: Sender<ProgressMessage>,
    build_names: F,
) -> Result<(), String>
where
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

        let html_content = std::fs::read_to_string(file_path)
            .map_err(|err| format!("Failed to read {}: {}", file_name, err))?;

        let document = Html::parse_document(&html_content);
        let msg_count = document.select(&message_selector).count();
        log(format!("  -> Found {} messages in {}", msg_count, file_name));

        for msg_element in document.select(&message_selector) {
            // Own sender: direct text only and never from forwarded/reply blocks.
            let sender_update = msg_element
                .select(&from_name_selector)
                .find(|el| !is_meta_from_name(*el))
                .map(direct_text)
                .filter(|s| !s.is_empty());

            let forwarded_from = msg_element
                .select(&from_name_selector)
                .find(|el| is_forwarded_from_name(*el))
                .map(direct_text)
                .filter(|s| !s.is_empty());

            if settings.hide_names {
                for name in [sender_update.as_ref(), forwarded_from.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    if seen_names.insert(name.clone()) {
                        names_in_order.push(name.clone());
                    }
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
                raw_entries.push(RawEntry {
                    sender_update,
                    body,
                    forwarded_from,
                });
            }
        }

        // Extraction phase progress: 0% -> 85%
        let extract_progress = 0.85 * ((idx + 1) as f32 / files.len() as f32);
        let _ = tx.send(ProgressMessage::Progress(extract_progress));
    }

    if raw_entries.is_empty() {
        return Err(
            "No messages found. Select a Telegram HTML export file (messages*.html).".to_string(),
        );
    }

    let participant_map = if settings.hide_names {
        match build_participant_map(&names_in_order, &custom_words, &build_names) {
            Ok(map) => {
                log(format!(
                    "Sender scan complete. Found {} participants.",
                    map.placeholders.len()
                ));
                map
            }
            Err(err) => {
                return Err(format!(
                    "Failed to compile combined names regex: {}",
                    err
                ));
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

    let mut current_sender = String::new();
    let total_entries = raw_entries.len().max(1);

    write_output_atomically(&output_path, |out_file| {
        // ── Phase 2: redact & write, entirely from memory (no disk re-reads) ──
        for (idx, entry) in raw_entries.into_iter().enumerate() {
            if let Some(name) = entry.sender_update {
                current_sender = if settings.hide_names {
                    participant_map
                        .name_map
                        .get(&name)
                        .or_else(|| participant_map.name_map_lower.get(&name.to_lowercase()))
                        .cloned()
                        .unwrap_or(name)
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
                let text = if let Some(forwarded_from) = entry.forwarded_from {
                    let author = if settings.hide_names {
                        participant_map
                            .name_map
                            .get(&forwarded_from)
                            .or_else(|| {
                                participant_map
                                    .name_map_lower
                                    .get(&forwarded_from.to_lowercase())
                            })
                            .cloned()
                            .unwrap_or(forwarded_from)
                    } else {
                        redact(
                            forwarded_from,
                            &settings,
                            &None,
                            &participant_map.name_map_lower,
                        )
                    };
                    format!("[Forwarded from {}] {}", author, text)
                } else {
                    text
                };
                let sender = if current_sender.is_empty() {
                    "[Unknown]"
                } else {
                    &current_sender
                };
                writeln!(out_file, "**{}**: {}\n", sender, text)
                    .map_err(|err| format!("Error writing to file: {}", err))?;
            }

            // Writing phase progress: 85% -> 100%
            if idx % 200 == 0 || idx + 1 == total_entries {
                let write_progress = 0.85 + 0.15 * ((idx + 1) as f32 / total_entries as f32);
                let _ = tx.send(ProgressMessage::Progress(write_progress));
            }
        }
        Ok(())
    })?;

    log("All files processed successfully!".to_string());
    let _ = tx.send(ProgressMessage::Finished(files.len(), output_path));
    Ok(())
}

