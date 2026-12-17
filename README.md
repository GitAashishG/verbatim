# Verbatim

A small macOS menu-bar app for long, technical dictation where accuracy matters more than speed. Press a shortcut, talk for as long as you like (up to 115 minutes), press it again: the audio goes to Azure Speech (MAI-Transcribe-2.5), and the text lands in an editable window and on the clipboard. Every recording and transcript is kept on this Mac in History.

FluidVoice stays the quick, on-device option. Use Verbatim for prompts, long notes and anything full of product names.

## Quick start (download, no build)

1. Download `Verbatim-0.2.0-arm64.dmg` from [Releases](https://github.com/GitAashishG/verbatim/releases/latest). It needs Apple Silicon and macOS 14 or later.
2. Open the DMG, then paste this into Terminal. Verbatim is ad-hoc signed with no Apple Developer ID, so macOS blocks it until the download quarantine flag is cleared:
   ```sh
   cp -R "/Volumes/Verbatim 0.2.0/Verbatim.app" /Applications/ && xattr -dr com.apple.quarantine /Applications/Verbatim.app && open /Applications/Verbatim.app
   ```
   You can also double-click `Install Verbatim.command` in the DMG. If macOS blocks the script, use the Terminal line.
3. Install the Azure CLI (`brew install azure-cli`), run `az login`, and put your Speech resource's endpoint in the config (Settings… > Open Config File). See [Azure setup](#azure-setup).
4. Press **⌃⌥⇧⌘D**, speak, and press it again.

## Build from source

Pushing a `v*` tag runs `.github/workflows/release.yml` on a GitHub-hosted macOS runner. It tests both product profiles, builds the public Verbatim DMG and publishes it to that GitHub Release. Dictate configuration is not available to the runner. Maintainers can run the same packaging locally with `make dmg`.


Requirements: macOS 14 or later, Homebrew Rust (`brew install rust`), the Azure CLI (`brew install azure-cli`), and an Azure Speech resource (see [Azure setup](#azure-setup)).

```sh
make install      # build, bundle, sign, copy to ~/Applications/Verbatim.app, launch
make uninstall    # remove the app and its login item; history, settings and logs are kept
make signing-identity   # once: a local signing certificate so permissions survive updates (see Permissions)
```

`make install` and `make uninstall` refuse to run while Verbatim is in use: a window or the HUD is on screen, or there was activity in the last 60 seconds (`verbatim install-check` explains which). `FORCE=1` overrides.

This is the canonical source for Verbatim and the internal Dictate build. `make install` builds Verbatim. `make install-dictate` builds Dictate with its existing bundle ID and `~/.config/dictate` paths. Both profiles use the same Rust source, tests and History schema.

## Try it

1. Run `make install`. A keycap icon appears in the menu bar.
2. Press **⌃⌥⇧⌘D** (CapsLock+D with Hyperkey), or your own shortcut from Settings. Allow the microphone the first time.
3. Speak. The HUD shows the time and input level; it says "Starting microphone…" until audio flows (USB webcams take a second or two). Drag it anywhere: it reappears there on that display (Settings > Reset HUD Position puts it back at the top centre).
4. Press the shortcut again. The text appears in a window and is already on the clipboard. Edit it if needed, then Copy or Close. Esc cancels a recording (it stays in History, marked cancelled).

With auto-paste on, Verbatim switches back to the app you were in and sends ⌘V, like FluidVoice: native fields, browsers, Edge/Chrome web apps, Electron apps and terminals alike. There is no window. When the app reports its text through Accessibility, the log line says whether the paste was verified; web views and terminals often don't, and then it says "sent; not confirmed". A window with the text appears only when the paste can't happen: the app didn't come back to the front, or secure input is on (a password field). The transcript stays on the clipboard and in History either way; Verbatim doesn't restore the previous clipboard (see docs/DECISIONS.md).

## Shortcut

The default is **⌃⌥⇧⌘D**, which neither macOS nor FluidVoice (Right Option) uses. Change it in **Settings… (⌘,)** with Record Shortcut:

- **A combination**, e.g. ⌃⌥Space. Lone letters and ⇧+letter are refused (they would fire while typing); macOS and FluidVoice collisions are flagged; if macOS won't register it, it's refused. The new shortcut works at once.
- **A lone modifier tap**, e.g. Right ⌘ tap or double-tap. Left/right ⌘ ⌥ ⌃ ⇧ and Fn/🌐 are supported. A tap means the key went down and up within 300 ms with nothing else pressed, so ⌥-letter typing and Hyper (Hyperkey adds ⌃⌥⇧⌘ to every key) never trigger it. Taps need **Input Monitoring** permission (Settings shows the status and a Grant button). Verbatim only listens; it never consumes or changes keys. Right ⌥ is FluidVoice's key, so Right ⌘ is the suggested tap.

The value is stored in `~/.config/verbatim/config.toml` as `shortcut = "ctrl+alt+shift+cmd+KeyD"`, `"tap:RightCommand"` or `"doubletap:RightCommand"`.

Polish has a separate `polish_shortcut` setting, `tap:RightCommand` by default. Either shortcut may start or stop a take. The shortcut used to stop decides the output: the normal shortcut uses the speech model's text, while the polish shortcut runs the AI cleanup pass. The Settings window can record or reset both.

## Settings

`~/.config/verbatim/config.toml` is the source of truth. The Settings window edits it in place and keeps your comments; after editing the file by hand, use **Reload Settings** in the menu.

The tracked `config.example.toml` documents the full shape with placeholders. Real configuration stays outside the repository in `~/.config/verbatim/config.toml` or `~/.config/dictate/config.toml`, and is never packaged or committed.

| Key | Default | Meaning |
|---|---|---|
| `shortcut` | `ctrl+alt+shift+cmd+KeyD` | See above |
| `polish_shortcut` | `tap:RightCommand` | Stop with this shortcut to run AI polish; either shortcut can start a take |
| `auto_paste` | `false` | Paste into the app that was in front when recording started (needs Accessibility) |
| `icon` | `keycap` | Menu-bar glyph: keycap, wave, quote, nib, cursor, monogram, quotes, wave-to-text, quill, Aa-arcs, or a path to a 22×22 template SVG |
| `history_days` | `0` | Delete history older than this many days; 0 keeps it forever |
| `style` | `verbatim` | MAI-Transcribe-2.5 output: `verbatim` or `clean` (drops fillers and false starts) |
| `locale` | empty | Force one language (e.g. `en-US`); empty lets MAI-Transcribe-2.5 detect it |
| `use_phrases` | `true` | Send the shared vocabulary |
| `max_minutes` | `115` | Recording stops itself here (the service limit is 2 hours) |
| `[mai]` | all empty | Speech resource for MAI-Transcribe-2.5: `endpoint` (required), `name` (optional, labels errors), `resource_group` (unused). See [Azure setup](#azure-setup) |
| `[fast]` | all empty | Speech resource for the Fast Transcription fallback: `endpoint` and `name` (required), `resource_group` (to fetch the key with `az`). See [Azure setup](#azure-setup) |
| `[polish]` | all empty | Azure OpenAI endpoint and deployment for optional cleanup. See [AI polish](#ai-polish) |

## Vocabulary

`~/.config/voice/phrases.txt` can be shared with other speech-to-text tools: one phrase per line, `#` starts a comment. Verbatim reads it at the start of each recording and sends it as `phraseList`.

What the service honours (docs plus probes on 2026-12-02):

- **Phrase lists work on both engines** and help a lot: on five technical sentences, MAI-Transcribe-2.5 went from 13.8% to 0.0% word error rate with the 248-phrase list (Fast Transcription: 12.5% to 5.0%).
- **MAI-Transcribe-2.5 rejects** more than 1,000 phrases or any phrase over 50 characters (HTTP 400). Very long lists of unrelated phrases make it return less, down to nothing.
- **Docs** cap multilingual lists at 200 phrases and 3,200 characters and recommend 200 otherwise.
- **Verbatim sends** up to 1,000 phrases and 3,200 characters in total, and skips phrases longer than 50 characters.
- **No speech model accepts a free-text prompt** ("custom prompting" is unsupported). Recognition uses phrase biasing; the optional AI polish pass carries the editing instructions instead.

## History

Every recording is kept, forever by default, in `~/Library/Application Support/Verbatim/history/YYYY/MM/DD/` as `<id>.flac` (16 kHz mono) plus `<id>.json`. Folders are 0700 and files 0600. Nothing is synced (Application Support isn't in iCloud) and nothing is logged.

- **Audio is written while you speak.** A crash or forced quit still leaves a playable file, which is recovered at the next launch. It's renamed into place before anything is uploaded, so a failed or cancelled transcription keeps the audio.
- **The JSON** records times, duration, source, status and every transcription version. A polished take keeps the raw speech-to-text text, the text sent to polish, the polished text, both models, the phrase-list hash, timings and any polish error. The final text is your edit from the result window, captured on Copy, Close, the next dictation or quit; it's the label that matters for fine-tuning. Polishing an old History item appends a version instead of replacing the original.
- **The phrase list** used for each version is saved once as `history/phrases/<hash>.txt`.
- **History… (⌘Y)** has search, Play, Copy, Polish, Re-transcribe (both add versions and keep the old ones), Reveal in Finder and Move to Trash. **Export Dataset…** writes a JSONL manifest with one line per transcribed recording: audio path, raw, polished and final text, edited flag, models, phrase-list file and metadata.
- **Retention** is set in Settings: keep forever (default), 1 year, 90, 30 or 7 days. Shortening it asks before deleting anything.

## Azure setup

Verbatim sends audio to the Azure AI Speech Fast Transcription REST API. Nothing is preset: until you configure a Speech resource, Verbatim says so at launch and on every dictation. Open **Settings… > Open Config File** (`~/.config/verbatim/config.toml`), fill in `[mai]`, `[fast]` or both, then choose **Reload Settings** in the menu.

```toml
[mai]      # primary: MAI-Transcribe-2.5, signed in with Microsoft Entra ID
name = ""  # optional; only labels error messages
resource_group = ""  # not used by [mai]
endpoint = "https://my-speech.cognitiveservices.azure.com"

[fast]     # fallback: the standard Fast Transcription model, with a resource key
name = "my-speech"       # required: the Keychain account for the key, and az's -n
resource_group = "my-rg" # needed only to fetch the key with az
endpoint = "https://my-speech.cognitiveservices.azure.com"  # or https://<region>.api.cognitive.microsoft.com
```

Both sections may point at the same resource. With both set, Verbatim tries MAI-Transcribe-2.5 and falls back to Fast Transcription if it fails. With only `[mai]`, a failure is reported as is. With only `[fast]`, Verbatim uses Fast Transcription directly.

### MAI-Transcribe-2.5 (`[mai]`): Entra sign-in, no key

- **`endpoint`**: the resource's custom-subdomain endpoint, `https://<subdomain>.cognitiveservices.azure.com`. Entra tokens work only on custom subdomains; a regional endpoint rejects them. To add a subdomain: `az cognitiveservices account update -g <group> -n <name> --custom-domain <subdomain>` (this can't be undone). Use a region where MAI-Transcribe-2.5 is available (see the Speech documentation).
- **Sign-in**: run `az login` on this Mac. Verbatim runs `az account get-access-token --scope https://cognitiveservices.azure.com/.default`, keeps the token in memory only, and renews it 5 minutes before it expires.
- **Role**: your account needs data access on the Speech resource: **Cognitive Services Speech User** (the role the Speech docs name; Speech Contributor also works) or the broader **Cognitive Services User**. For example: `az role assignment create --assignee <you@example.com> --role "Cognitive Services Speech User" --scope <resource ID>`.
- **`name` and `resource_group`** aren't needed. The code never uses them for MAI, apart from putting `name` in error messages.

### Fast Transcription (`[fast]`): resource key in the Keychain

This engine always authenticates with a resource key (`Ocp-Apim-Subscription-Key`), so `endpoint` can be the custom subdomain or the regional endpoint. Verbatim looks for the key in this order:

1. In memory, for the life of the process.
2. In the login Keychain: a generic password with service `com.aashishg.verbatim` and account = `[fast] name`. Verbatim reads it with user interaction turned off, so it never shows a Keychain prompt.
3. From Azure: `az cognitiveservices account keys list -g <resource_group> -n <name> --query key1`, then saved to the Keychain item above. This needs `az login` and permission to list keys (`Microsoft.CognitiveServices/accounts/listKeys/action`, included in Cognitive Services User, Cognitive Services Contributor, Contributor and Owner; Cognitive Services Speech User can't list keys).

Either set `resource_group` and let `az` fetch the key (recommended), or store the key yourself and leave `resource_group` empty:

```sh
security add-generic-password -U -A -s com.aashishg.verbatim -a <name> -w   # prompts for the key
```

`-A` matters: an item created with `security` otherwise trusts only `security`, and Verbatim, which never prompts, can't read it. It also lets any app running as you read the key without asking; if that's too broad, use the `az` route. If the service rejects a stored key (HTTP 401 or 403), Verbatim fetches a fresh one with `az` once; with `resource_group` empty it reports the key as unusable instead, and you replace the item. A rebuilt app with an ad-hoc signature can't read an item an earlier build saved, so it fetches the key again with `az` and saves it over the old one.

## Speech service

| Order | Engine | Resource | Auth |
|---|---|---|---|
| 1 | MAI-Transcribe-2.5 (Fast Transcription `enhancedMode`) | `[mai]`, custom subdomain | Entra token from `az account get-access-token`, held in memory, renewed 5 minutes before expiry and refreshed when recording starts |
| 2, if 1 fails | Fast Transcription, standard model | `[fast]`, custom subdomain or regional endpoint | Resource key from the login Keychain, fetched with `az cognitiveservices account keys list` when missing |

Limits: audio under 2 hours and 250 MB per request (the REST reference). Verbatim's 16 kHz mono FLAC runs about 1.1 MB per minute, so 115 minutes fits in one request and nothing is chunked. A 30-minute file transcribed in 15 s with 0.06% WER.

Cost: MAI-Transcribe-2.5 is $0.10 per audio hour (promotional through 31 Dec 2026).

## Permissions

| Permission | When | Why |
|---|---|---|
| Microphone | First recording | Recording |
| Input Monitoring | Only for modifier-tap shortcuts | Listen-only event tap for flagsChanged |
| Accessibility | Only for auto-paste | Sending ⌘V to the previous app |

Permissions belong to the app's signature. An ad-hoc signature (the default) changes with every build, so after each `make install` the launch line in `~/Library/Logs/Verbatim.log` shows `input_monitoring=missing accessibility=missing` and they must be granted again: in System Settings > Privacy & Security > Input Monitoring and Accessibility, remove the old Verbatim entry, add `~/Applications/Verbatim.app`, then quit and reopen it. `make signing-identity` creates a self-signed "Verbatim Local Signing" certificate in the login keychain once (`scripts/signing-identity.sh` says exactly what it touches); every later build is signed with it and keeps its grants. Clear stale grants with `tccutil reset Microphone com.aashishg.verbatim` (or `ListenEvent`, `Accessibility`).

## Command line

```sh
verbatim transcribe memo.m4a [--engine auto|mai|fast] [--no-phrases] [--style clean] [--polish] [--json]
verbatim encode memo.m4a memo.flac        # the exact FLAC the service would get
verbatim ctl toggle|cancel|settings|history|record-shortcut|close|locate|show-last
verbatim ctl transcribe memo.m4a          # the running app transcribes a file into History
```

`transcribe` runs the app's pipeline: Core Audio decoding, the same resampler and FLAC encoder, and the same engines. Use the bundled binary, `~/Applications/Verbatim.app/Contents/MacOS/verbatim`. `bench/stt_bench.py` measures WER and latency on synthetic technical sentences (live requests; they cost a few cents). `python3 bench/profile.py target/release/verbatim dev 30` measures memory and CPU of a hidden `VERBATIM_INSTANCE=dev` instance with a simulated microphone.

Use `--polish` to run the AI pass from the command line. The resulting JSON includes `raw_text`, `text`, `polish_model` and `polish_error`, so a failed polish is visible without hiding the speech model output.

## Memory

Idle, Verbatim uses about 12 MB of memory footprint, the same as a bare AppKit menu-bar app (13 MB measured). Audio streams to its history file as you speak, and the upload streams from that file, so neither recording nor transcribing holds the take in memory: a 30-minute dictation stays flat. Windows are built when opened and released when closed.

## Troubleshooting

- **"No sound was captured"**: allow Verbatim under Privacy & Security > Microphone, and check the input device in Sound settings.
- **The first words are missing**: wait for the HUD to change from "Starting microphone…" to "Recording".
- **"… is not set up"**: a required key under `[mai]` or `[fast]` is empty; see [Azure setup](#azure-setup).
- **`az get-access-token` errors**: run `az login`. Conditional Access may need an interactive sign-in. HTTP 401 or 403 from MAI-Transcribe-2.5 usually means the endpoint isn't a custom subdomain or your account lacks the role.
- **The shortcut does nothing**: open Settings; it reports why the shortcut isn't active (taken by another app, or Input Monitoring is missing for taps).
- **Logs**: `~/Library/Logs/Verbatim.log` has timings and error codes only, never text, audio, tokens or keys.

## AI polish

The polish shortcut runs an optional Azure OpenAI request after speech recognition. It asks a copy editor to remove filler words and false starts, and fix grammar and punctuation. It preserves the wording, order, technical names, code, commands, URLs and numbers, and returns no commentary. It uses Azure OpenAI's v1 chat-completions route. The polish model receives only the completed transcript. The shared vocabulary remains on the MAI transcription request and is not sent to the polish model.

For reasoning-capable deployments, polish explicitly uses `reasoning_effort: "none"`. The completion budget scales with transcript length, so short requests do not reserve unnecessary reasoning or output capacity. The app warms Entra and the Azure connection while recording. Polish has a hard 3-second request deadline. If it expires, Verbatim delivers the raw transcript and records the timeout in History.

Configure an Azure OpenAI resource with a deployment that supports v1 chat completions:

```toml
[polish]
endpoint = "https://<resource>.cognitiveservices.azure.com/openai/responses"
deployment = "<deployment-name>"
```

Verbatim gets the Entra token from `az account get-access-token --scope https://cognitiveservices.azure.com/.default`, so it stores no Azure OpenAI key. The signed-in account needs access to the resource, such as the Cognitive Services OpenAI User role. Transcript text goes to that Azure OpenAI resource only when the take is stopped with the polish shortcut, `--polish` is used, or you click Polish in History. The audio stays with Azure Speech; Verbatim never logs transcript text or tokens.

Polish takes force the MAI transcription style to `verbatim` so History keeps the complete speech output. If cleanup fails or times out, Verbatim delivers the raw transcript, shows a short notice and records the error. You can retry cleanup later from History without re-transcribing the audio.

## License

MIT. See [LICENSE](LICENSE).
