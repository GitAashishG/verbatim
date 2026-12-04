# Decisions

## Native Rust (objc2 + AppKit) instead of Tauri v2 (2026-12-02)

Both are Rust. The question was whether the UI should be native AppKit through `objc2` or a WebView through Tauri v2.

Measured on this Mac (arm64, macOS 27). The Tauri row is a minimal tray app with one hidden 400×300 window, built with plain `cargo build --release`. The Verbatim row is this app with every feature.

| | Tauri v2 probe | Verbatim (native) |
|---|---|---|
| Crates (`cargo tree -e normal`, unique) | 266 | 115 |
| Clean release build | 70 s | 30 s |
| Release binary, stripped | 6.6 MiB | 2.7 MiB |
| Idle RSS | 147 MiB (85 app + 63 in 3 WebKit helpers) | 31 MiB |
| Idle memory footprint | 57 MB | 13 MB |
| Idle CPU | 0.0% | 0.0% |
| Processes | 4 | 1 |

Native wins on every footprint number, and the UI here is small: a status item, a HUD panel, a text window, Settings and History. Tauri's advantages (cross-platform UI and web skills) don't matter for a macOS menu-bar utility. AppKit also gives the system text view (spell check, undo, services), template images for the menu bar, and window levels for a HUD that never takes focus.

Costs: AppKit through objc2 is verbose and uses some `unsafe`. Windows are laid out by hand with frames. A Linux or Windows port would need its own UI layer; the capture, encoding, STT and history modules are portable.

## Toolchain and crates

The Rust toolchain is the Homebrew `rust` bottle (no rustup needed). Crates come from crates.io, pinned by `Cargo.lock`; builds use `--locked`.

Dependencies are kept to things macOS can't provide: `cpal` (Core Audio input), `flacenc` (pure-Rust FLAC encoder), `global-hotkey` (Carbon hotkeys), `ureq` with rustls and the platform verifier (HTTP with the system trust store), `security-framework` (Keychain), and `serde`, `toml` and `toml_edit`. File decoding uses Core Audio's ExtAudioFile directly; resampling is a 70-line windowed-sinc resampler.

## Speech service, auth and limits

- **Two engines, one API:** MAI-Transcribe-2 through Fast Transcription `enhancedMode` on the `[mai]` resource, falling back to the standard Fast Transcription model on the `[fast]` resource. Both can be the same resource.
- **Entra for the primary.** A Speech resource with a custom subdomain accepts a bearer token from `az account get-access-token --scope https://cognitiveservices.azure.com/.default` (verified with a live request). Speech documents the Cognitive Services Speech User or Speech Contributor role for this. No key is stored for the primary.
- **A key for the fallback.** A regional endpoint (`https://<region>.api.cognitive.microsoft.com`) rejected the same token with HTTP 400, since Entra tokens need a custom subdomain. The fallback therefore always uses a resource key: fetched once with `az` into the login Keychain, read without user interaction, and re-fetched when a rebuilt binary can't read it.
- **No chunking.** The REST reference allows audio under 2 hours and 250 MB. 16 kHz mono FLAC is about 1.1 MB per minute, so recordings stop themselves at 115 minutes and always fit one request. A 30.4-minute file took 15 s (0.06% WER).
- **FLAC is encoded in-process, while recording.** Stopping costs one 4,096-sample block, not the whole take, and the same bytes stream to the history file.

## Vocabulary

Phrase lists are honoured by both engines (MAI-Transcribe-2 documents `phraseList.phrases` as keyword biasing). Custom prompting is supported by none. Probed limits on MAI-Transcribe-2: at most 1,000 phrases and 50 characters per phrase, otherwise HTTP 400. Lists around 20,000+ characters of unrelated terms produced empty transcripts. Verbatim sends at most 1,000 phrases and 3,200 characters (the documented multilingual cap) and skips phrases over 50 characters.

## History by default

Every recording and transcript is kept for later fine-tuning, replacing an earlier "don't keep audio" default. Data stays in `~/Library/Application Support/Verbatim/history` (not synced), with 0700/0600 permissions. The edited final text is captured because it's the training label.

## Shortcut

Default ⌃⌥⇧⌘D, which is Hyper+D with Hyperkey and isn't used by macOS or FluidVoice (Right Option). Lone modifier taps (a FluidVoice habit) use a listen-only CGEventTap. That needs Input Monitoring, not Accessibility, and is installed only while a tap shortcut is configured. Right ⌘ tap is the suggested tap since FluidVoice owns Right ⌥.

## Auto-paste: always send ⌘V, verify best effort (2026-12-02)

The first version required Accessibility to show a focused text field before pasting. Chromium apps (Edge and Chrome PWAs) and Electron expose no tree unless asked, and terminals report a field that doesn't change, so every paste there fell back to the window. Now, like FluidVoice's "reliable paste", Verbatim always sends ⌘V once the previous app is in front and secure input is off. It sets `AXManualAccessibility` on the target first (Chromium/Electron then build their tree; `AXEnhancedUserInterface` is avoided because it makes some apps animate and move windows). The check afterwards only labels the log line (verified, or sent but not confirmable); the result window appears only for known failures: the app didn't come to the front, secure input was on, or the key event couldn't be created.

**The transcript stays on the clipboard.** FluidVoice pastes through a temporary clipboard entry and restores the previous contents. Verbatim doesn't restore: copying to the clipboard is part of its contract, and when a paste can't be confirmed the clipboard is the only immediate way to paste it again. History keeps every transcript too, so nothing on the clipboard is the sole copy of a transcript; the cost is that whatever was on the clipboard before a dictation is replaced.

## Signing

Ad-hoc signatures change with every build, and TCC ties Microphone, Input Monitoring and Accessibility to the designated requirement, so each install silently dropped the grants (a stale entry even shows ON in System Settings). `scripts/signing-identity.sh` creates a self-signed "Verbatim Local Signing" identity in the login keychain, once and only when you run it; the Makefile signs with it when present, and the requirement becomes `identifier "com.aashishg.verbatim" and certificate leaf = H"…"`, stable across rebuilds. The first codesign shows a one-time keychain prompt (Always Allow).
