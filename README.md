<h1 align="center">tg-anonymizer</h1>

<p align="center">
  Telegram HTML chat exports to anonymized Markdown files.<br>
  Everything runs on your computer.
</p>

<p align="center">
  <img alt="Version" src="https://img.shields.io/badge/version-0.5.0-006494?style=for-the-badge&labelColor=1a2530">&nbsp;&nbsp;&nbsp;
  <img alt="Platforms" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-006494?style=for-the-badge&labelColor=1a2530">&nbsp;&nbsp;&nbsp;
  <img alt="License" src="https://img.shields.io/badge/license-GPLv3-006494?style=for-the-badge&labelColor=1a2530">
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/-Rust-1a2530?style=flat-square&logo=rust&logoColor=9BCBFB">&nbsp;&nbsp;
  <img alt="egui" src="https://img.shields.io/badge/-egui-1a2530?style=flat-square">&nbsp;&nbsp;
  <img alt="scraper" src="https://img.shields.io/badge/-scraper-1a2530?style=flat-square">&nbsp;&nbsp;
  <img alt="regex" src="https://img.shields.io/badge/-regex-1a2530?style=flat-square">&nbsp;&nbsp;
  <img alt="Markdown" src="https://img.shields.io/badge/-Markdown-1a2530?style=flat-square&logo=markdown&logoColor=9BCBFB">
</p>

<p align="center">
  <img src="docs/screenshots/clean.png?v=2" alt="tg-anonymizer after processing a Telegram export" width="560">
</p>

tg-anonymizer turns Telegram chat HTML exports into clean, anonymized Markdown files. Participant names, phone numbers, emails, links, card numbers, addresses, and API keys or tokens are replaced with placeholders, and the result is saved to a `.md` file you choose.

[Screenshots](#screenshots) · [Features](#features) · [Usage](#usage) · [Building from source](#building-from-source) · [Privacy](#privacy) · [License](#license)

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/empty.png?v=2" alt="tg-anonymizer Clean tab"><br><sub>Clean tab. Drop Telegram HTML exports here or click to add files.</sub></td>
    <td width="50%"><img src="docs/screenshots/files.png?v=2" alt="Selected Telegram export files"><br><sub>Files selected. Start Cleaning writes the anonymized Markdown.</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/screenshots/settings.png?v=2" alt="Anonymization settings"><br><sub>Settings. Each type of sensitive data can be toggled on its own.</sub></td>
    <td width="50%"><img src="docs/screenshots/logs.png?v=3" alt="Processing log"><br><sub>Log shows message counts per file as each file is processed.</sub></td>
  </tr>
</table>

## Features

- Drag and drop HTML files from Telegram's "Export chat history", or browse for them
- Toggle each anonymization option on its own:
  - Participant names, first/last-name aliases and `@username` mentions: `[Participant N]`, `[NAME]`, `[USERNAME]`
  - Phone numbers: `[PHONE]`
  - Email addresses: `[EMAIL]`
  - Web links & URLs: `[LINK]`
  - Credit / debit card numbers: `[CARD]`
  - Physical addresses: `[ADDRESS]`
  - API keys, bot tokens, access tokens: `[TOKEN]`
- Custom words / names (comma- or newline-separated in Settings): `[CUSTOM]`
- Names are matched case-insensitively; if an alias belongs to several participants it is replaced with `[NAME]`. Inflected forms (e.g. `Ивану` from `Иван`) are not detected automatically — add them to Custom words / names.
- Log shows message counts per file as each file is processed
- Forwarded messages are marked `[Forwarded from [Participant N]]` and the original author is anonymized
- Processes thousands of messages per second using background threads
- Ships as a single native binary for Windows, macOS and Linux, with no installer
- No data is sent anywhere

## Usage

1. In Telegram, open the chat, click the three-dot menu (⋮), and choose **Export chat history**.
2. Open the app (for example, `tg-anonymizer.exe` on Windows).
3. Drag the exported `messages*.html` files, or the whole folder, onto the app.
4. Choose what to anonymize in **Settings**.
5. Click **Start Cleaning** and pick where to save the `.md` file.

## Building from source

You need [Rust](https://rustup.rs/) (stable, 1.75+) and C/C++ build tools for your platform.

```sh
git clone https://github.com/meoteq/tg-anonymizer
cd tg-anonymizer
cargo build --release
```

The binary is written to:
* Windows: `target/release/tg-anonymizer.exe`
* macOS/Linux: `target/release/tg-anonymizer`

## Privacy

All processing happens locally. Your chat history never leaves your machine.

## License

GPL-3.0
