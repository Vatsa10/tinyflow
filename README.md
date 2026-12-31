# TinyFlow

Hold a key, speak, let go: the text is typed where your cursor is. A menu bar dictation app for macOS that runs
entirely on the Mac, built on [tinyasr](https://github.com/dkaraush/tinyasr) (speech recognition),
tinylid (spoken-language detection) and [tlottie](https://github.com/dkaraush/tlottie) (the overlay's animation).

- **One app, nothing else to install.** `TinyFlow.app` is about 45 MB with the engine and an
  English/Spanish/Italian/Portuguese model inside. No Python, no server, no account, no network use while dictating.
- **Light.** About 105 MiB of memory with one language pack loaded (measured on the engine, see Testing). The
  microphone is open only while you dictate.
- **Live.** Speech is recognized while you talk, so the text is ready when you let go. A small overlay shows only
  your voice level. The final text comes from a second, full-context pass and has punctuation and capitals.
- **75 languages**, in 38 packs of about 30 to 38 MB. Add any of them in the app. The spoken language is detected
  automatically among the ones installed.

![The overlay](docs/overlay-preview.png)

*A mock-up of the overlay built from the app's real animation frames, not a screenshot.*

## Build and install

On the Mac, with [Rust](https://rustup.rs) and the Xcode command line tools (`xcode-select --install`):

```bash
INSTALL=1 scripts/build-app.sh
```

That downloads the model files (43 MB, once), builds, and puts `TinyFlow.app` in `dist/` and `/Applications`.
Variations:

```bash
PACKS="en-es-it-pt hi-mr-ur" scripts/build-app.sh   # bundle other or more language packs
```

```bash
UNIVERSAL=1 DMG=1 scripts/build-app.sh              # Apple silicon + Intel, and a .dmg to hand to others
```

The app is signed ad hoc, which is fine on your own Mac. Two consequences: macOS asks for the permissions again
after every rebuild (the signature changes), and a copy given to someone else is stopped by Gatekeeper until they
right-click it and choose Open. Signing with a Developer ID (`SIGN_IDENTITY="Developer ID Application: …"`) avoids
both.

## Using it

On first launch macOS asks for two permissions:

- **Microphone**, to hear you.
- **Accessibility**, to notice the dictation key in any app and to press ⌘V there.

Text goes to the text cursor of the app that has keyboard focus, on whichever display that is. If you would rather
hover over a field than click into it, turn on *Typing › Click at the mouse pointer first*: TinyFlow then
clicks where the pointer is before inserting. It is off by default because a click also presses whatever is under
the pointer.

| | |
|---|---|
| Hold **Right Option**, speak, release | The text is inserted at the cursor |
| Tap it twice | Hands-free: recording stays on until you press the key once more |
| **Esc** while recording | Cancel |
| A short accidental tap, or the key used as a modifier (⌥E) | Ignored |

Click the menu bar icon, or open TinyFlow again, for its window (a right click does nothing). It has the permissions,
languages, shortcut, how text is inserted, the dictionary, past dictations to copy, and *Open at login*. Closing it
leaves TinyFlow running in the menu bar; *General › Quit* or ⌘Q ends it.

![The window](docs/window.png)

### Changing the shortcut

The *Shortcut* page offers Right Option, Right Command, Right Control, Right Shift and Fn, and **Record…**:
click it and press what you want. That can be a modifier key by itself, left or right (press and
release it), or any key with modifiers, such as ⌃⌥Space or ⇧⌘D, or a function key alone, such as F5. A key that
types something needs ⌃, ⌥ or ⌘ with it; Esc keeps the current shortcut. A combination is kept from the app in
front while it is the shortcut. In `config.json` the same is written as `"hotkey": "ctrl+option+space"`.

If you choose **Fn**, set System Settings › Keyboard › "Press 🌐 key to" to *Do Nothing*, or macOS will also open
the emoji picker.

### Dictionary, replacements and other settings

The *Dictionary* page has both. They and every other setting are in `config.json`, which *General › Settings file*
opens (`~/Library/Application Support/TinyFlow/config.json`). It is read again at the next dictation; a file with a
mistake is reported on the *Home* page and the previous settings stay in use.

```json
{
  "hotkey": "right_option",
  "mode": "hold",
  "language": "auto",
  "auto_languages": ["en", "hi"],
  "dictionary": ["TinyASR", "Kubernetes", "Priya"],
  "replacements": { "my email": "me@example.com", "tiny flow": "TinyFlow" },
  "remove_fillers": true,
  "format_numbers": true,
  "voice_commands": false,
  "ellipsis": "strip",
  "insert": "paste",
  "click_before_insert": false,
  "keep_mic_ready": false,
  "restore_clipboard": true,
  "trailing_space": true,
  "overlay_screen": "focus",
  "max_seconds": 600
}
```

- `dictionary`: names and terms the recognizer should lean toward.
- `replacements`: spoken phrase to inserted text, matched on whole words, any capitalization.
- `auto_languages`: what auto-detect chooses among; leave empty for every installed language. The *Languages*
  page sets it.
- `remove_fillers`: drops "um" and "uh", words said twice by a slip ("I I want"), and a value corrected on the spot
  ("at five, no sorry, six"; only a number for a number, a day for a day, a month for a month) (English).
- `format_numbers`: 42, 7,458.7, $25.50, ₹2,50,000, 12%, 3:30 PM, 21st, however the recognizer wrote them; one to nine
  stay words (English).
- `voice_commands`: "new line" and "new paragraph", said as their own sentence, become line breaks (English).
- `keep_mic_ready`: keeps the microphone open between dictations, so the 0.45 s before the key went down are
  part of the recording and the first word is never clipped while the device starts. The price is that macOS
  shows its microphone indicator all the time. Off by default.
- `click_before_insert`: see above.
- `overlay_screen`: with several displays, the overlay opens on the one whose window has keyboard focus
  (`focus`, the default: that is where the text will land) or on the one the mouse pointer is on (`pointer`).
- `ellipsis`: the recognizer writes "..." when the audio stops mid-thought, which a released key can look like.
  `strip` (default) drops it, `period` writes a full stop, `keep` leaves it.

### Languages

*Languages › Add a language* downloads a pack into `~/Library/Application Support/TinyFlow/models`.
A `.tzf` (or `.tzf.gz`) file dropped into that folder by hand is picked up too. To see all packs:

```bash
cargo run --release -p tinyflow-cli -- fetch --list
```

### Changing language while speaking

With *Detect automatically* you can go from one language to another in a dictation, and each part is written in its
own language and script. It works for any languages whose packs are installed. Switch on the ones you use under
*Languages › Languages I speak*: similar languages (Hindi, Urdu and Marathi, say) are easily confused when all of them are possible.

A change is noticed from phrase to phrase (about 3 s); a short phrase between two others may be taken for their
language. English with an accent stays English: a phrase that two recognizers write in the same words is taken for the
language of those words, even if it sounds like another. Of two spellings of one language (*Hindi* and *Hindi (English
words in Devanagari)*) auto-detect uses one. This recognizes speech, it does not translate it. It covers the first 10 minutes of a dictation.

## How it works

```
crates/core   everything between microphone samples and the text to insert; no platform code
  engine      live recognition (tinyasr session), language auto-detect (tinylid), model cache
  mixed       which language each phrase is in, when it changes on the way
  text        fillers and slips, spoken line breaks, replacements, how the text ends
  numbers     English numbers, money and times in one written form
  hotkey      the shortcut: presets, recorded combinations, the ⌘V key for the keyboard layout in use
  trigger     what pressing it does, as a state machine over key events and time
  recording   pre-roll, and when a recording ends after the key is released
  anim        the overlay's Lottie animations (tlottie) and easing
  store, catalog, config, history, system
crates/app    the macOS shell (Rust, AppKit through objc2)
  hotkey      two event taps: modifiers are only listened to; keys are filtered for Esc and the shortcut
  audio       an Audio Queue delivering 16 kHz mono floats, per dictation or kept open
  hud         the glass overlay
  paste       clipboard + ⌘V on any keyboard layout, the earlier clipboard put back; or typed characters
  window      the settings window: pages described as data, drawn on glass
  menu, perm  the menu bar icon and what clicks do; the two permissions
crates/cli    the same engine on WAV files, for testing anywhere
```

A dictation: key down starts an Audio Queue and an engine session at once. Audio goes to the session in 40 ms
pieces; its streaming pass follows along, and it re-decodes each sentence with full context at pauses.
With auto-detect, recognition starts in the language used last; tinylid listens after 1, 2, 5, 10 and 20 s of
speech and, when it is sure of another language, the recording so far is replayed into a session for that one.
After key-up the recording goes on until the voice has stopped (0.12 s of quiet, judged against the room's own
noise floor; at most 0.6 s), so a key released a little early does not cut the last word. The finished text is
cleaned up and offered on the clipboard lazily, marked transient (clipboard managers skip it) and kept on this Mac
(not sent to other devices). ⌘V is pressed on the key that types "v" in the keyboard layout in use. Once the app in
front has actually read the text, and not before, the earlier clipboard is put back, unless something else was
copied meanwhile; if nothing reads it within 2 s the paste did not take, and the text stays on the clipboard.

### The interface

Black and white, on real glass: the overlay is the system's translucent HUD material (a live blur of what is behind
it, which macOS turns solid under *Reduce Transparency*), with a hairline of light at its edge and white content.
Its motion follows the rules in [Emil Kowalski's design-engineering skills](https://github.com/emilkowalski/skills),
applied to a native surface:

- **No entrance animation.** The overlay is summoned by a key, many times a day; it is there on key-down.
- **The bars are feedback, not decoration.** Their height is the microphone level, 1:1 and continuous.
- **It leaves with a 140 ms fade** on the strong ease-out curve `cubic-bezier(0.23, 1, 0.32, 1)`.
- **Reduce Motion** removes the fade and the idle shimmer; **Increase Contrast** strengthens the edge.

## Compared with Hex

[Hex](https://github.com/anomalyco/hex) is the same idea done at a much larger scale; I read its source (v3.9.1)
to compare and to learn from it.

| | TinyFlow | Hex 3.9.1 |
|---|---|---|
| Speech model | tinyasr, ~31 MB per pack, bundled | Parakeet 0.6B (731 MB) by default; Whisper, Qwen3-ASR and others up to 2.4 GB; downloaded on first run |
| English accuracy | Good, not the best: tinyasr reports 7.8 % WER on FLEURS | Better: large models (Hex reports 1.6 % WER for its default on its own benchmark) |
| Languages | 75, auto-detected by a separate 4 MB model | By model; auto-detect through Whisper |
| Live words while speaking | No | Experimental (Labs) |
| App | ~45 MB, AppKit, 7 system frameworks | Custom GPU interface; its own notes put the GPU device near 150 MB |
| Microphone | Opened on key-down; optionally kept open with a 450 ms pre-roll | Kept open by default, with a 450 ms pre-roll |
| macOS | 11+, Apple silicon and Intel | 15+, Apple silicon |
| Platforms | macOS (the engine also runs on Linux) | macOS, Windows, Linux |
| Beyond dictation | Nothing | Screenshots, screen recording, annotation, per-app output steps, LLM rewrite |

In short: Hex is the better choice if you want the highest accuracy and its many features and have the disk and
memory for it; TinyFlow is for a small, quick, multilingual dictation key that is one file.

Taken from how Hex does things (ideas, not code), where it makes dictation better:

- Modifier keys are watched with a listen-only tap (a filtering one can disturb other apps' modifier handling), and
  the taps are checked and re-enabled on a timer.
- The pasted text is a lazy clipboard promise, so the earlier clipboard is restored when the text has been read
  rather than on a timer, which would lose the paste in a slow app.
- The clipboard text is marked transient, is not shared through Universal Clipboard, and is never overwritten if
  something else was copied.
- ⌘V follows the keyboard layout (Dvorak, "Dvorak - QWERTY ⌘", non-Latin layouts).
- The recording ends when the voice does, not a fixed time after key-up.
- A key release the taps missed is noticed and made up for: from the key's state where macOS reports it, from the
  next key pressed, or from 3 s of silence after the key events were interrupted.
- An optional always-ready microphone with pre-roll (Hex's default; here a choice, because it keeps the macOS
  microphone indicator lit).
- The overlay can open on the pointer's display (`overlay_screen`).

Left out: muting or pausing media while recording, per-app output rules and LLM rewriting, and the extra
confirmation before cancelling a long recording (more settings than benefit here). Preferring the built-in
microphone over a Bluetooth one would help headset users and is not done yet.

## Testing

What was run, on Linux x86-64 (the engine and everything in `crates/core` is platform independent):

- `scripts/eval.py`: speaks the sentences of `scripts/eval.tsv` with four macOS voices (two Indian, one American, one
  British), dictates them and scores numbers, money, times, slips, words that must stay, silence, quiet speech,
  clipped starts and long dictations. Several `--cli` compare builds.
- `cargo test --workspace`: 69 unit tests and 6 end-to-end tests on real recordings (live text, auto-detect
  switching language, silence, cancel, the length limit, clean-up).
- The CLI on real speech in 10 languages with auto-detect starting from English: English, German, Spanish, French,
  Italian, Japanese, Korean, Portuguese (human recordings with reference transcripts), Hindi and Russian
  (synthetic voices). All were detected; transcripts matched the references apart from single words.
- All 38 model packs load and report exactly the languages in the catalog; the in-app downloader fetched and
  installed a pack that is byte-identical to the reference.
- Silence, pink noise and a sine tone give no text; quiet (-22 dB) and noisy speech are still recognized.
- Memory: 104 MiB peak with one pack, 109 MiB with language detection, 228 MiB while two packs are loaded.
- Bundle assembly: `Info.plist` and the entitlements parse, and the models inside the bundle load.

- The shortcut logic on its own: parsing and recording shortcuts, hold / double-tap / toggle / cancel, which key
  pastes on US, Dvorak, "Dvorak - QWERTY ⌘" and Russian layouts (simulated), the pre-roll buffer, and the release
  tail against quiet and noisy rooms.

What was **not** run: the macOS app itself. No Mac was available where this was built, so `crates/app` was
type-checked and compiled to machine code for both `aarch64-apple-darwin` and `x86_64-apple-darwin` (everything but
the final link, which needs Apple's linker), and reviewed, but never launched. The shortcut taps, microphone, overlay,
paste (including reading the keyboard layout and the lazy clipboard), the click at the pointer and the permission
flows are therefore untested on a real Mac. `.github/workflows/build.yml` builds, tests and
packages on a macOS runner if the project is pushed to GitHub.

To repeat the engine tests:

```bash
scripts/fetch-models.sh && cargo test --workspace
```

```bash
cargo run --release -p tinyflow-cli -- transcribe --realtime --partials crates/core/tests/data/en_why_should_one_halt.wav
```

## Troubleshooting

- **The key does nothing.** The *Home* page shows *Allow…* next to Accessibility when the permission is missing. After
  granting it, the key works within a couple of seconds; if not, quit and reopen. After a rebuild macOS needs the
  permission again: TinyFlow clears its old entry and opens its window, so click *Allow…* and switch it on. If it is
  still not accepted, remove TinyFlow in System Settings › Privacy & Security › Accessibility and add it again.
- **"Copied" instead of pasted.** Same cause: without Accessibility the app cannot press ⌘V, so it leaves the text
  on the clipboard.
- **Text stops after 10 to 15 words.** Fixed: versions before the fix ended a held recording after about 4 s when
  macOS did not report the key as held. Rebuild with `INSTALL=1 scripts/build-app.sh`.
- **Wrong language, or part of the text missing after a change of language.** Choose *Detect automatically* and switch
  on only the languages you speak under *Languages › Languages I speak*. Their packs must be installed.
- **Log:** `~/Library/Application Support/TinyFlow/tinyflow.log` (never contains dictated text).

## License

Apache-2.0, as tinyasr and its models. See [NOTICE.md](NOTICE.md) for the third-party work inside.
