use std::path::PathBuf;
use std::sync::mpsc::Sender;

mod patterns;
mod redact;
mod export;

pub use redact::parse_custom_words;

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
// MAIN ENTRY POINT
// ─────────────────────────────────────────────────────────────────────────────

pub fn run_processing(
    files: Vec<PathBuf>,
    output_path: PathBuf,
    settings: AnonymizeSettings,
    custom_words: Vec<String>,
    tx: Sender<ProgressMessage>,
) {
    if let Err(err) = export::run_processing_with(
        files,
        output_path,
        settings,
        custom_words,
        tx.clone(),
        redact::build_names_regex,
    ) {
        let _ = tx.send(ProgressMessage::Error(err));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::export::{run_processing_with, write_output_atomically};
    use super::redact::{build_names_regex, build_participant_map, redact};
    use regex::Regex;
    use std::collections::HashMap;
    use std::io::Write;
    use std::path::PathBuf;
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
        run_and_collect_with_words(files, output_path, settings, Vec::new())
    }

    fn run_and_collect_with_words(
        files: Vec<PathBuf>,
        output_path: PathBuf,
        settings: AnonymizeSettings,
        custom_words: Vec<String>,
    ) -> Vec<ProgressMessage> {
        let (tx, rx) = mpsc::channel();
        run_processing(files, output_path, settings, custom_words, tx);
        rx.try_iter().collect()
    }

    fn run_single_html(label: &str, html: &str, settings: AnonymizeSettings) -> String {
        run_single_html_with_words(label, html, settings, Vec::new())
    }

    fn run_single_html_with_words(
        label: &str,
        html: &str,
        settings: AnonymizeSettings,
        custom_words: Vec<String>,
    ) -> String {
        let dir = unique_temp_dir(label);
        let input = dir.join("messages.html");
        let output = dir.join("out.md");
        std::fs::write(&input, html).unwrap();

        let messages = run_and_collect_with_words(vec![input], output.clone(), settings, custom_words);
        assert!(messages
            .iter()
            .any(|m| matches!(m, ProgressMessage::Finished(..))));
        let content = std::fs::read_to_string(&output).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        content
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

    fn redact_with_map(text: &str, names: &[&str], custom_words: &[&str]) -> String {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        let custom_words: Vec<String> = custom_words.iter().map(|w| w.to_string()).collect();
        let map = build_participant_map(&names, &custom_words, &build_names_regex).unwrap();
        redact(
            text.to_string(),
            &all_enabled(),
            &map.names_re,
            &map.name_map_lower,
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
    fn participant_aliases_are_redacted() {
        assert_eq!(
            redact_with_map(
                "Иван Петров, Иван и петров, Иванов",
                &["Иван Петров"],
                &[]
            ),
            "[Participant 1], [Participant 1] и [Participant 1], Иванов"
        );
        assert_eq!(
            redact_with_map(
                "Иван Петров, Иван Сидоров и Иван",
                &["Иван Петров", "Иван Сидоров"],
                &[]
            ),
            "[Participant 1], [Participant 2] и [NAME]"
        );
        assert_eq!(
            redact_with_map(
                "Иван и Иван Петров",
                &["Иван", "Иван Петров"],
                &[]
            ),
            "[Participant 1] и [Participant 2]"
        );
    }

    #[test]
    fn deleted_account_and_parentheses_do_not_create_aliases() {
        assert_eq!(
            redact_with_map(
                "Deleted Account написал в account",
                &["Deleted Account"],
                &[]
            ),
            "[Participant 1] написал в account"
        );
        assert_eq!(
            redact_with_map(
                "Удалённый аккаунт и аккаунт",
                &["Удалённый аккаунт"],
                &[]
            ),
            "[Participant 1] и аккаунт"
        );
        assert_eq!(
            redact_with_map(
                "John (work) и work, John",
                &["John (work)"],
                &[]
            ),
            "[Participant 1] и work, [Participant 1]"
        );

        let names = vec![
            "van der Berg".to_string(),
            "Li Petrov".to_string(),
            "12345 Smith".to_string(),
        ];
        let map = build_participant_map(&names, &[], &build_names_regex).unwrap();
        assert_eq!(map.name_map_lower["berg"], "[Participant 1]");
        assert_eq!(map.name_map_lower["petrov"], "[Participant 2]");
        assert_eq!(map.name_map_lower["smith"], "[Participant 3]");
        for bad in ["van", "der", "li", "12345"] {
            assert!(
                !map.name_map_lower.contains_key(bad),
                "must not create alias: {bad}"
            );
        }
    }

    #[test]
    fn custom_words_are_redacted_and_do_not_corrupt_placeholders() {
        assert_eq!(
            redact_with_map(
                "C++ и a.b, секрет; AXB",
                &[],
                &["C++", "a.b", "Секрет"]
            ),
            "[CUSTOM] и [CUSTOM], [CUSTOM]; AXB"
        );
        assert_eq!(
            redact_with_map("Иван и Participant", &["Иван"], &["Participant"]),
            "[Participant 1] и [CUSTOM]"
        );
        assert_eq!(
            parse_custom_words("C++, Секрет\n  a.b ,, \n"),
            vec!["C++", "Секрет", "a.b"]
        );
        assert!(parse_custom_words(" \n, ").is_empty());

        let html = html_with_messages(&[("Анна", "Анна и Секрет")]);
        let content = run_single_html_with_words(
            "custom-words",
            &html,
            all_enabled(),
            vec!["Анна".to_string(), "Секрет".to_string()],
        );
        assert_eq!(content, "**[CUSTOM]**: [CUSTOM] и [CUSTOM]\n\n");
    }

    #[test]
    fn logs_do_not_contain_real_names() {
        let dir = unique_temp_dir("logs-privacy");
        let input = dir.join("messages.html");
        let output = dir.join("out.md");
        std::fs::write(
            &input,
            html_with_messages(&[("Анна Петрова", "привет")]),
        )
        .unwrap();

        let messages = run_and_collect(vec![input], output.clone(), all_enabled());
        for msg in &messages {
            if let ProgressMessage::Log(s) | ProgressMessage::Error(s) = msg {
                assert!(
                    !s.contains("Анна") && !s.contains("Петрова"),
                    "log leaks real name: {s}"
                );
            }
        }
        let content = std::fs::read_to_string(&output).unwrap();
        assert!(content.contains("[Participant 1]"));
        assert!(!content.contains("Анна"));

        let _ = std::fs::remove_dir_all(&dir);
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
            "8(999)1234567",
            "+7(999)1234567",
            "+380(67)1234567",
            "8 (999) 123-45-67",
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
            "+380(67)12345",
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
            "2200 1234 5678 9012 3",
            "2200 1234 5678 9012 34",
            "2200 1234 5678 9012 345",
            "22001234567890123",
            "220012345678901234",
            "2200123456789012345",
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
            "123456789012345",
            "22001234567890123456",
            "2024-12-30",
            "30.12.2024 12:34",
        ] {
            assert_eq!(redact_all(text), text, "should not be treated as card: {text}");
        }
    }

    #[test]
    fn jwt_and_bearer_tokens_are_redacted() {
        let jws = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        assert_eq!(redact_all(jws), "[TOKEN]");
        assert_eq!(redact_all(&format!("Bearer {jws}")), "[TOKEN]");
        assert_eq!(redact_all(&format!("Bearer {jws}.")), "[TOKEN].");
        assert_eq!(redact_all(&format!("токен {jws}, ок")), "токен [TOKEN], ок");

        let jwe = "eyJhbGciOiJSU0EtT0FFUCIsImVuYyI6IkEyNTZHQ00ifQ..iv123.cipher123.tag123";
        assert_eq!(redact_all(jwe), "[TOKEN]");
        assert_eq!(redact_all(&format!("Bearer {jwe}")), "[TOKEN]");
        assert_eq!(redact_all(&format!("Bearer {jwe}.")), "[TOKEN].");

        let unsigned = "eyJhbGciOiJub25lIn0.eyJzdWIiOiIxIn0.";
        assert_eq!(redact_all(unsigned), "[TOKEN].");

        let bearer = "abcdefghijklmnopqrstuvwxyz1234";
        assert_eq!(redact_all(&format!("Bearer {bearer}.")), "[TOKEN].");
        assert_eq!(redact_all("Bearer abc"), "Bearer abc");
        assert_eq!(redact_all("eyJhbGciOiJIUzI1NiJ9"), "eyJhbGciOiJIUzI1NiJ9");
    }

    #[test]
    fn api_keys_are_redacted() {
        let keys = [
            "sk-proj-abc123def456ghi789jkl",
            "sk-ant-api03-abcdefghijklmnopqrstuvwxyz",
            "github_pat_11ABCDEFG0123456789_abcdefghijklmnopqrstuvwxyz0123456789",
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        ];
        for key in keys {
            assert_eq!(redact_all(key), "[TOKEN]", "key should be redacted: {key}");
            assert_eq!(
                redact_all(&format!("key {key} ok")),
                "key [TOKEN] ok",
                "key inside text should be redacted: {key}"
            );
        }
        for text in ["sk-test", "github_pat_short", "normal words"] {
            assert_eq!(redact_all(text), text, "should not be redacted: {text}");
        }
    }

    #[test]
    fn links_are_redacted_only_with_boundaries() {
        for link in [
            "https://example.com/a",
            "www.example.com",
            "t.me/channel",
            "x.com/user",
        ] {
            assert_eq!(redact_all(link), "[LINK]", "link should be redacted: {link}");
        }
        for text in ["netflix.com/title", "example.com", "myx.com/user"] {
            assert_eq!(redact_all(text), text, "should not be a link: {text}");
        }
    }

    #[test]
    fn addresses_are_redacted_in_both_orders() {
        let cases = [
            ("на ул. Ленина пробка и я опоздаю", "на [ADDRESS] пробка и я опоздаю"),
            ("на ул. ленина пробка", "на [ADDRESS] пробка"),
            ("ул. ленина, д. 5", "[ADDRESS]"),
            ("ул ленина д 5", "[ADDRESS]"),
            ("ул. 8 Марта, д. 1", "[ADDRESS]"),
            ("ул. 40 лет Октября", "[ADDRESS]"),
            ("ул. 40 лет Октября, 3", "[ADDRESS]"),
            ("ул. Мамина-Сибиряка, д. 5", "[ADDRESS]"),
            ("ул.Ленина, д. 5", "[ADDRESS]"),
            ("ул. Ленина 5", "[ADDRESS]"),
            ("ул. Ленина, д. 5/2", "[ADDRESS]"),
            ("ул. Ленина, д. 5/2а", "[ADDRESS]"),
            ("Тверская улица, 7", "[ADDRESS]"),
            ("Тверская ул., 7/2", "[ADDRESS]"),
            ("Тверская улица, д. 7", "[ADDRESS]"),
            ("д. 12, кв. 5", "[ADDRESS]"),
            ("д. 12/2а, кв. 5", "[ADDRESS]"),
        ];
        for (input, expected) in cases {
            assert_eq!(redact_all(input), expected, "address: {input}");
        }
        for text in [
            "наш дом стоит на площади",
            "площадь",
            "переулок",
            "улица",
            "дом 5",
        ] {
            assert_eq!(redact_all(text), text, "should not be an address: {text}");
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

        let (tx, _rx) = mpsc::channel();
        let err = run_processing_with(
            vec![input],
            output.clone(),
            all_enabled(),
            Vec::new(),
            tx,
            |_names: &[String]| -> Result<Regex, regex::Error> {
                Err(regex::Error::CompiledTooBig(1))
            },
        )
        .unwrap_err();

        assert!(err.contains("Failed to compile combined names regex"));
        assert!(
            !output.exists(),
            "output file must not be created on failure"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_export_html_reports_error_instead_of_empty_output() {
        let dir = unique_temp_dir("non-export");
        let input = dir.join("index.html");
        let output = dir.join("out.md");
        std::fs::write(
            &input,
            "<html><body><h1>Not a Telegram export</h1></body></html>",
        )
        .unwrap();
        std::fs::write(&output, "old content").unwrap();

        let messages = run_and_collect(vec![input], output.clone(), all_enabled());
        let errors: Vec<_> = messages
            .iter()
            .filter_map(|m| match m {
                ProgressMessage::Error(e) => Some(e),
                _ => None,
            })
            .collect();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("No messages found"));
        assert!(!messages
            .iter()
            .any(|m| matches!(m, ProgressMessage::Finished(..))));
        assert_eq!(std::fs::read_to_string(&output).unwrap(), "old content");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wrapper_reports_single_error_and_keeps_existing_output() {
        let dir = unique_temp_dir("error-keeps-output");
        let missing = dir.join("missing.html");
        let output = dir.join("out.md");
        std::fs::write(&output, "old content").unwrap();

        let messages = run_and_collect(vec![missing], output.clone(), all_enabled());
        let errors: Vec<_> = messages
            .iter()
            .filter_map(|m| match m {
                ProgressMessage::Error(e) => Some(e),
                _ => None,
            })
            .collect();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("Failed to read"));
        assert!(!messages
            .iter()
            .any(|m| matches!(m, ProgressMessage::Finished(..))));
        assert_eq!(std::fs::read_to_string(&output).unwrap(), "old content");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_output_replaces_only_after_successful_write() {
        let dir = unique_temp_dir("atomic-output");
        let path = dir.join("out.md");
        std::fs::write(&path, "old").unwrap();

        let err = write_output_atomically(&path, |out_file| {
            out_file
                .write_all(b"partial")
                .map_err(|e| format!("{e}"))?;
            Err("simulated write failure".to_string())
        })
        .unwrap_err();
        assert_eq!(err, "simulated write failure");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        write_output_atomically(&path, |out_file| {
            out_file.write_all(b"new").map_err(|e| format!("{e}"))?;
            Ok(())
        })
        .unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![std::ffi::OsString::from("out.md")]);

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
        let map = build_participant_map(&names, &[], &build_names_regex).unwrap();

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

    #[test]
    fn forwarded_message_keeps_own_sender_and_redacts_author() {
        let html = r##"<html><body>
<div class="message default clearfix">
  <div class="body">
    <div class="pull_right date details">12:00</div>
    <div class="from_name">Анна</div>
    <div class="text">своё сообщение</div>
  </div>
</div>
<div class="message default clearfix">
  <div class="body">
    <div class="pull_right date details">12:01</div>
    <div class="from_name">Анна</div>
    <div class="forwarded body">
      <div class="from_name">Павел <span class="date details">12:00</span></div>
      <div class="text">Павел писал: привет, Анна</div>
    </div>
  </div>
</div>
<div class="message default clearfix">
  <div class="body">
    <div class="pull_right date details">12:02</div>
    <div class="reply_to details">
      <div class="from_name">Цитата</div>
      <a href="#go_to_message1">this message</a>
    </div>
    <div class="from_name">Борис</div>
    <div class="text">ответ</div>
  </div>
</div>
</body></html>"##;

        let content = run_single_html("forwarded-own", html, all_enabled());
        assert_eq!(
            content,
            concat!(
                "**[Participant 1]**: своё сообщение\n\n",
                "**[Participant 1]**: [Forwarded from [Participant 2]] [Participant 2] писал: привет, [Participant 1]\n\n",
                "**[Participant 3]**: ответ\n\n",
            )
        );
    }

    #[test]
    fn joined_forwarded_does_not_change_current_sender() {
        let html = r##"<html><body>
<div class="message default clearfix">
  <div class="from_name">Анна</div>
  <div class="text">первое</div>
</div>
<div class="message default clearfix joined">
  <div class="forwarded body">
    <div class="from_name">Павел</div>
    <div class="text">переслано</div>
  </div>
</div>
<div class="message default clearfix joined">
  <div class="text">второе от Анны</div>
</div>
</body></html>"##;

        let content = run_single_html("forwarded-joined", html, all_enabled());
        assert_eq!(
            content,
            concat!(
                "**[Participant 1]**: первое\n\n",
                "**[Participant 1]**: [Forwarded from [Participant 2]] переслано\n\n",
                "**[Participant 1]**: второе от Анны\n\n",
            )
        );
    }

    #[test]
    fn forwarded_author_is_redacted_with_other_rules_when_names_disabled() {
        let html = r##"<html><body>
<div class="message default clearfix">
  <div class="from_name">Анна</div>
  <div class="forwarded body">
    <div class="from_name">Павел 89991234567</div>
    <div class="text">привет</div>
  </div>
</div>
</body></html>"##;

        let mut settings = all_enabled();
        settings.hide_names = false;
        let content = run_single_html("forwarded-no-names", html, settings);
        assert_eq!(
            content,
            "**Анна**: [Forwarded from Павел [PHONE]] привет\n\n"
        );
    }
}
