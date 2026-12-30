use once_cell::sync::Lazy;
use regex::Regex;

// Credit / debit card numbers: 16-19 digits with or without separators, and Amex 4-6-5.
pub(super) static CARD_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?x)
        \b(?:
          (?:\d{4}[\s\-.]){4}\d{1,3}   # 17-19 digits with separators
          |
          (?:\d{4}[\s\-.]){3}\d{4}     # 4-4-4-4 with separators
          |
          \d{16,19}                    # raw 16-19 digits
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
pub(super) static PHONE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?x)
        (?:^|[^0-9])
        (
          (?:\+[1-9]\d{0,2}|[78])[\s\-.]?\(\d{2,4}\)[\s\-.]?\d{3}[\s\-.]?\d{2}[\s\-.]?\d{2}  # country/8 + parenthesized area code, optional separators
          |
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
pub(super) static EMAIL_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}\b").unwrap()
});

// @username mentions (tied to the "Participant Names" toggle). The leading
// boundary is consumed because the `regex` crate has no lookbehind: group 1
// is the boundary character (or start of text), group 2 is the username.
pub(super) static USERNAME_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(^|[^\w@])(@[A-Za-z0-9_]{3,32})\b").unwrap()
});

// Web links — http/https/ftp + bare t.me / vk.com etc. without protocol
pub(super) static LINK_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(?:https?://|ftp://|www\.)\S+|\b(?:t\.me|vk\.com|discord\.gg|instagram\.com|twitter\.com|x\.com|youtube\.com|youtu\.be)/\S*",
    )
    .unwrap()
});

// ─── Address patterns ───────────────────────────────────────────────────────
// Prefix order with a house number: street name up to 4 words in any case.
pub(super) static ADDR_RU_HOUSE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?iux)
        \b(?:улица|ул|пр-?т?|проспект|переулок|пер|бульвар|б-р|шоссе|набережная|наб|площадь|пл|тупик|туп)(?:\.\s*|\s+)
        [А-Яа-яёЁA-Za-z0-9]+(?:-[А-Яа-яёЁA-Za-z0-9]+)*
        (?:\s+[А-Яа-яёЁA-Za-z0-9]+(?:-[А-Яа-яёЁA-Za-z0-9]+)*){0,3}
        [,\s]+(?:(?:д|дом)\.?\s*)?
        \d+[а-яА-ЯёЁA-Za-z]?(?:/\d+[а-яА-ЯёЁA-Za-z]?)?
        (?:[,\s]+(?:кв|квартира|оф|офис)\.?\s*\d+[а-яА-ЯёЁA-Za-z]?)?
        \b",
    )
    .unwrap()
});
// Reverse order with a house number: "Тверская улица, 7" / "Тверская ул., 7/2".
pub(super) static ADDR_RU_REVERSE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?iux)
        \b
        [А-Яа-яёЁA-Za-z0-9]+(?:-[А-Яа-яёЁA-Za-z0-9]+)*
        (?:\s+[А-Яа-яёЁA-Za-z0-9]+(?:-[А-Яа-яёЁA-Za-z0-9]+)*){0,3}
        \s+(?:улица|ул)\.?[,\s]+
        (?:(?:д|дом)\.?\s*)?
        \d+[а-яА-ЯёЁA-Za-z]?(?:/\d+[а-яА-ЯёЁA-Za-z]?)?
        (?:[,\s]+(?:кв|квартира|оф|офис)\.?\s*\d+[а-яА-ЯёЁA-Za-z]?)?
        \b",
    )
    .unwrap()
});
// Prefix order without a house number: up to 3 capitalized/digit words
// (plus the "лет" connector), e.g. "ул. 40 лет Октября".
pub(super) static ADDR_RU_CAP: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?iux)
        \b(?:улица|ул|пр-?т?|проспект|переулок|пер|бульвар|б-р|шоссе|набережная|наб|площадь|пл|тупик|туп)(?:\.\s*|\s+)
        (?-i:[А-ЯЁA-Z0-9])[А-Яа-яёЁA-Za-z0-9]*(?:-[А-Яа-яёЁA-Za-z0-9]+)*
        (?:\s+(?:(?-i:[А-ЯЁA-Z0-9])[А-Яа-яёЁA-Za-z0-9]*(?:-[А-Яа-яёЁA-Za-z0-9]+)*|лет)){0,2}
        \b",
    )
    .unwrap()
});
// Prefix order without a house number, lowercase name: one word only.
pub(super) static ADDR_RU_LOWER: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?iux)
        \b(?:улица|ул|пр-?т?|проспект|переулок|пер|бульвар|б-р|шоссе|набережная|наб|площадь|пл|тупик|туп)(?:\.\s*|\s+)
        (?-i:[а-яёa-z])[А-Яа-яёЁA-Za-z0-9]*(?:-[А-Яа-яёЁA-Za-z0-9]+)*
        \b",
    )
    .unwrap()
});
// "д. 12, кв. 5" without a street name
pub(super) static ADDR_RU_SHORT: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?iu)\b(д|дом)\.?\s*\d+[а-яА-ЯёЁA-Za-z]?(?:/\d+[а-яА-ЯёЁA-Za-z]?)?[,\s]+(кв|квартира|оф|офис)\.?\s*\d+\b",
    )
    .unwrap()
});

// ─── Token / API key patterns ────────────────────────────────────────────────
// Telegram bot tokens:  123456789:ABCDEFGxxxxxxxxxxxxxxxxxxxxxxx
pub(super) static TG_BOT_TOKEN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b\d{8,12}:[A-Za-z0-9_\-]{30,60}\b").unwrap()
});
// Generic high-entropy hex tokens. Minimum raised to 40 chars (SHA1+) rather
// than 32 (MD5-length) to cut down on false positives against Telegram
// message/file ids and other incidental 32-char hex strings that show up in
// ordinary chat content but aren't secrets.
pub(super) static HEX_TOKEN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b[A-Fa-f0-9]{40,}\b").unwrap()
});
// Common API key patterns: sk-*, ghp_*, github_pat_*, ya_*, AIza*, AKIA* etc.
pub(super) static API_KEY_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(?:sk-[A-Za-z0-9_\-]{20,}|github_pat_[A-Za-z0-9_]{22,}|ghp_[A-Za-z0-9]{36}|ghs_[A-Za-z0-9]{36}|ya_[A-Za-z0-9_\-]{30,}|AIza[A-Za-z0-9_\-]{35}|AKIA[A-Z0-9]{16}|xoxb-[A-Za-z0-9\-]+|xoxp-[A-Za-z0-9\-]+)\b",
    )
    .unwrap()
});
// JWT/JWS/JWE tokens, with or without "Bearer", including empty JWE parts ("..").
pub(super) static JWT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:\b(?i:Bearer)\s+|\b)eyJ[A-Za-z0-9_\-]+(?:\.+[A-Za-z0-9_\-]+){1,4}=*").unwrap()
});
// Bearer tokens inside text (e.g. "Bearer eyJhb..." or any other bearer token)
pub(super) static BEARER_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9\-_~+/]{20,}(?:\.[A-Za-z0-9\-_~+/]+)*=*").unwrap()
});
// High-entropy alphanumeric tokens (20+ chars mixing letters and digits).
// Actual redaction additionally requires len >= 24 and a mix of upper/lower/
// digit (see `redact`), which keeps this from firing on ordinary long words,
// usernames, or hashtags.
pub(super) static ALNUM_TOKEN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b[A-Za-z0-9]{20,}\b").unwrap()
});
