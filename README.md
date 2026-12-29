# Telegram HTML → Markdown Cleaner

Desktop app that converts Telegram chat HTML exports into anonymized Markdown files.

## Features

- Drag and drop HTML files from Telegram's "Export chat history", or browse for them
- Toggle each anonymization option on its own:
  - Participant names → `[Participant N]`
  - Phone numbers → `[PHONE]`
  - Email addresses → `[EMAIL]`
  - Web links & URLs → `[LINK]`
  - Credit / debit card numbers → `[CARD]`
  - Physical addresses → `[ADDRESS]`
  - API keys, bot tokens, access tokens → `[TOKEN]`
- Log shows message counts per file as each file is processed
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
