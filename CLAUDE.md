# CLAUDE.md

## Project Overview

AIctionary is a Tauri-based desktop dictionary application with AI-powered explanations. It combines a React frontend with a Rust backend, providing offline dictionary lookups with optional LLM-based semantic explanations and word comparisons.

## Guidelines

- You don't have to run any of the development servers.
- Commit finished work directly with a clearly described commit message. Do not copy commit messages to the clipboard.
- Work directly on `main`. Do not create feature branches or pull requests.

## Architecture

### State Management Pattern

The app uses a **single source of truth** pattern with Jotai atoms and sync components:

1. **Settings State** (`src/shared/state/settings.ts`)

   - All user preferences stored in `settingsAtom` (persisted to localStorage)
   - Includes: theme, language, LLM config, dictionary cache, keyboard shortcuts

2. **Sync Components** (`src/app/appearance-sync.tsx`)

   - Bridge between Jotai state and external libraries
   - Syncs settings changes to: next-themes (theme), DOM (accent color), react-i18next (language)
   - Pattern: `useEffect` watches settings atom → updates external systems
   - Important: Don't bypass sync components; always update settings atom

3. **Settings Hooks** (`src/features/settings/hooks/use-settings.ts`)
   - Provides `updateTheme()`, `updateLanguage()`, `updateLlm()`, etc.
   - Components should use these hooks, not modify atoms directly

### Feature-Based Structure

```
src/
├── app/                  # App-level setup (providers, router, layout, sync)
├── features/             # Feature modules (main, statistics, settings)
│   ├── main/            # Dictionary lookup and word definitions
│   ├── statistics/      # Usage tracking and analytics
│   └── settings/        # User preferences
├── shared/              # Cross-feature code
│   ├── components/      # Reusable UI components
│   ├── locales/         # i18n translation files (en, zh)
│   ├── services/        # i18n configuration
│   ├── state/           # Jotai atoms (settings)
│   └── types/           # TypeScript types
└── components/ui/       # shadcn/ui components
```

### Internationalization (i18n)

- Uses **react-i18next** with two languages: English (en) and Simplified Chinese (zh)
- Translation files: `src/shared/locales/{en,zh}/translation.json`
- Configuration: `src/shared/services/i18n.ts` (imported in `main.tsx`)
- Language syncing: Handled by `AppearanceSync` component
- Pattern: `const { t } = useTranslation()` → `t("namespace.key")`
- All user-facing text must use translation keys (140+ strings already translated)

### Tauri Integration

- Frontend communicates with Rust backend via `@tauri-apps/api`
- Example: persisting a generated entry uses `invoke("upsert_dictionary_entry", { ... })`
- Backend code in `src-tauri/src/`

### Platform Targets

The app is desktop-first but the Android target compiles and packages. Anything
that only exists on desktop is fenced off in three places at once, and all three
have to agree or the build breaks on one platform or the other:

1. **`Cargo.toml`** — desktop-only crates live under
   `[target.'cfg(not(any(target_os = "android", target_os = "ios")))'.dependencies]`:
   the tray-icon feature of `tauri`, `tauri-plugin-global-shortcut`,
   `tauri-plugin-autostart`, `tauri-plugin-single-instance` and
   `tauri-plugin-mcp-bridge`. `reqwest` is split by target:
   the system TLS stack on desktop, `rustls-tls` on mobile, because
   `default-tls` links native-tls against an OpenSSL that does not exist on
   Android. Every mobile-side `reqwest` entry must keep
   `default-features = false` or `default-tls` sneaks back in through the
   default feature set.
2. **Rust code** — `#[cfg(desktop)]` / `#[cfg(mobile)]`. Commands the frontend
   calls unconditionally keep their signature on both platforms and get a
   mobile counterpart instead of disappearing: `setup_shortcuts` reports an
   empty result rather than vanishing from the invoke handler.
3. **`capabilities/`** — `default.json` holds only permissions that resolve on
   every platform; `desktop.json` carries the plugin-backed ones
   (`autostart`, `mcp-bridge`) and the dock/taskbar window permissions, gated
   by its `platforms` list.

Windows follow the same rule: `tauri.conf.json` lists only the main window,
because its window list applies to mobile too. Desktop-only windows such as
the popup are built in Rust under `#[cfg(desktop)]`.

All four TTS providers, including the keyless Edge default, work on Android —
see "Edge TTS and proxies" below for why Edge needed its own client to get
there.

Mobile uses the responsive shell with safe-area insets and bottom navigation.
Desktop-only settings remain hidden. iOS additionally hides the desktop updater
and external dictionary-folder controls, and resolves the sandbox dictionary
path on each launch because iOS updates can change the container UUID.

#### Building for iOS / TestFlight

The committed Xcode project lives in `src-tauri/gen/apple`; edit `project.yml`
and regenerate with XcodeGen. `project.yml` points at the committed
`Info.plist` through `INFOPLIST_FILE` and must not have an `info:` block:
XcodeGen would regenerate the plist from it on every release build and drop
the keys the Tauri CLI and plugins write there, such as the deep-link
`CFBundleURLTypes` (build 1.3 shipped without them this way). The Tauri CLI
syncs the version and build number from `tauri.conf.json` into the plist.
`scripts/verify-ios-ipa.py` checks the exported IPA for the version, the build
number and the URL schemes before upload. iOS uses the SDK's SQLite (`libsqlite3.tbd`), while
other platforms retain bundled SQLite. The deployment target is iOS 16.4 to
match Tailwind v4's WebKit requirement.

`scripts/release-ios.sh BUILD_NUMBER [--upload]` archives, exports, and optionally
uploads using the existing App Store Connect API key in 1Password. Distribution
signing uses a separate Apple Distribution certificate and App Store profile,
also backed up in 1Password. See `docs/ios-release.md` for provisioning, simulator
build caveats, and the external TestFlight review workflow. A public group link
does not mean Apple has approved the build.

#### Building for Android

`src-tauri/gen/android` is generated by `tauri android init` and committed. A
build needs `ANDROID_HOME`, `NDK_HOME`, and a JDK Gradle accepts — Gradle 8.14.3
does not run on JDK 25, so point `JAVA_HOME` at JDK 21:

```bash
export ANDROID_HOME=<sdk>
export NDK_HOME=$ANDROID_HOME/ndk/<version>
export JAVA_HOME=<jdk-21>
bunx tauri android build --apk --target aarch64
```

Behind a proxy, Gradle ignores `http_proxy`/`https_proxy` and reads only JVM
system properties, so pass them via `GRADLE_OPTS`
(`-Dhttp.proxyHost=... -Dhttp.proxyPort=...`). Leave `nonProxyHosts` out of
`GRADLE_OPTS`: `gradlew` runs that variable through `eval`, which parses the
option's `|` separators as shell pipes.

### Popup lookup window

A left click on the tray icon, or the `keyboard.popupQuery` global shortcut,
toggles a small always-on-top lookup panel (`src-tauri/src/popup.rs`).

- It is a second Vite page: `popup.html` → `src/popup.tsx` →
  `src/features/popup`. It mounts `WindowProviders` (state, theme, language,
  audio/Anki/network runtime) but not `AppProviders`, whose dictionary
  setup, tray/autostart and update check must run once, in the main window.
  Its permissions live in `capabilities/popup.json`.
- It runs lookups and LLM generation in its own state; windows share
  settings and history only through localStorage. "Open full entry" calls
  `open_main_window` with the finished result, which Rust emits to the main
  window as `open-lookup-result` before showing it. Nothing streams between
  windows.
- The macOS menu bar icon is `src-tauri/icons/tray-template.png`: the logo's
  silhouette as a template image, 36 px because tray-icon draws it 18 pt tall
  (a smaller bitmap blurs on Retina). Regenerate it with
  `scripts/build-tray-icon.py` whenever `icons/icon.png` changes. Windows and
  Linux use the colored app icon.
- It hides on focus loss. A tray click on an open panel blurs it before the
  click arrives, so a toggle within 300 ms of a blur-hide is treated as the
  close it was meant to be.
- Placement: beside the tray icon, on the side facing the screen centre
  (below the macOS menu bar, above a Windows taskbar), clamped to the work
  area; from the shortcut, launcher-style on the monitor under the pointer.
  Linux delivers no tray click events, so there only the shortcut opens it.
- tao's "physical" positions are only physical on Windows. On macOS and GTK
  they are logical × the scale of whichever screen they came from, so the
  pointer, tray rect and monitor bounds are converted into one desktop space
  (logical there, physical on Windows) before they are compared. Tauri's
  `monitor_from_point` skips that conversion on macOS and misses the monitor
  on Retina displays — don't use it.

### `aictionary://` URL scheme

`aictionary://lookup?word=<term>` opens a word's entry from any app, shortcut,
script or link, on every platform (`tauri-plugin-deep-link`).

- The scheme is declared once, under `plugins.deep-link` in
  `tauri.conf.json`. The plugin's build script writes it into the iOS
  `Info.plist` (`CFBundleURLTypes`) and the Android manifest (the
  `DEEP LINK PLUGIN` intent-filter block) when Cargo runs it; the committed
  copies are that output. Cargo caches the build script, so a build after an
  unrelated change does not write the scheme again. Nothing else may rewrite
  those files (see "Building for iOS / TestFlight"). The
  desktop bundler registers it on macOS and in the Windows/Linux installers;
  `register_deep_links` in `lib.rs` also registers it at runtime on Linux
  (non-integrated AppImages) and in Windows debug builds.
- The plugin is held to 2.4 on both sides (`~2.4.10` in Cargo and npm): 2.5
  and later require tauri 2.12. Move it together with the framework.
- On Windows and Linux a link starts a second process; single-instance (with
  its `deep-link` feature, and registered as the first plugin) forwards it
  to the running one. On desktop Rust only raises the main window.
- The main window does the lookup (`useDeepLinkLookup`). A link that
  launched the app is read with `getCurrent()`, later ones arrive as events.
  Lookups wait for `dictionaryPathSettledAtom`, which `DictionaryCacheSync`
  sets once this launch's dictionary path is known — on iOS the persisted
  path is stale after every update.
- Parsing lives in `src/shared/lib/lookup-url.ts`. Unknown actions, missing
  words and queries over 100 characters are rejected with a toast instead of
  guessed at.
- **A link never starts a generation.** Any app or web page can open one, so
  link lookups run as `search(word, { origin: "link" })`: a dictionary miss
  sets `generationOfferAtom` and shows `GenerationOffer`, and only its button
  sends the request to the user's model. Keep it that way for any future
  externally triggered lookup.

### Auto-updates

Desktop builds ship `tauri-plugin-updater` (desktop-only dependency, like the
other window-manager plugins). Installed apps poll
`releases/latest/download/latest.json`, which CI assembles from the updater
artifacts: macOS updates from `*.app.tar.gz`, Windows from the `.msi`
(passive install mode), Linux from the `.AppImage`. Android has no in-app
install and keeps the release-page toast instead — the frontend picks the
path via `isMobileHost()`.

Update packages are minisign-signed. The private key lives at
`~/.tauri/aictionary-updater.key` (no password) and in the repo secret
`TAURI_SIGNING_PRIVATE_KEY`; the public key is embedded in
`tauri.conf.json` under `plugins.updater.pubkey`. **Losing the private key
breaks the update chain**: already-installed apps verify against the old
public key, so a new key means every user has to update manually once. The
`.sig` files never reach the release page — their contents are embedded in
`latest.json` and the files deleted before upload.

### macOS signing and notarization

Release DMGs are signed with the team's `Developer ID Application`
identity (team `L7GVXT64TV`) and notarized through an App Store Connect
API key, otherwise Gatekeeper refuses to open the app. The Tauri bundler
does the whole dance for the `.app` itself — hardened-runtime signing,
notary submission, stapling — as soon as the `APPLE_*` environment
variables are set; nothing in `tauri.conf.json` refers to signing. It only
*signs* the DMG around the app, and Gatekeeper assesses the disk image on
open before it looks inside, so CI and the local script submit the DMG to
`notarytool` and staple it as a separate step.

- **CI** (`.github/workflows/tauri-release.yml`): the macOS jobs read
  `APPLE_CERTIFICATE` (base64 `.p12`), `APPLE_CERTIFICATE_PASSWORD`,
  `APPLE_SIGNING_IDENTITY`, `APPLE_TEAM_ID`, `APPLE_API_KEY`,
  `APPLE_API_ISSUER` and `APPLE_API_KEY_P8` from repository secrets. The
  `.p8` is written to the runner temp dir and exposed as
  `APPLE_API_KEY_PATH`; a verify step runs `spctl` and `stapler validate`
  so an unnotarized bundle cannot reach the release page. Missing secrets
  fail the job instead of producing an ad-hoc build.
- **Locally**: `scripts/release-macos.sh` builds and verifies the same way,
  and `scripts/notary-setup.sh` stores a `notarytool` keychain profile for
  ad-hoc `xcrun notarytool` use. `scripts/export-signing-identity.swift`
  re-exports the identity as a `.p12` when the certificate is renewed
  (`security export` cannot pick a single identity).
- **Secrets of record** live in 1Password (vault Private):
  "Aictionary Notarization (App Store Connect API Key)" holds the `.p8`,
  key ID and issuer ID; "Aictionary Developer ID Application (signing
  identity p12)" holds the `.p12` and its password. The `.p8` can only be
  downloaded once from App Store Connect, so those items are the backup.
  `*.p8` and `*.p12` are git-ignored.

### Edge TTS and proxies

`src-tauri/src/edge_tts.rs` speaks Microsoft's read-aloud protocol directly
instead of using the `msedge-tts` crate. Two things forced that:

- **Android.** The crate verifies TLS through `rustls-platform-verifier`, which
  needs a JNI handshake and a Kotlin AAR on the classpath — and the dependency
  graph contained two incompatible versions of it at once (0.6.2 behind the
  websocket, 0.7.0 behind the voice list), so no single AAR could satisfy both.
  Bundled webpki roots sidestep the platform trust store entirely.
- **Proxies.** The crate dials a raw `TcpStream`, so it sees neither the
  environment nor the platform's proxy pane. Some networks reset the websocket
  upgrade while answering ordinary HTTPS from the same host, which leaves the
  keyless default provider dead with `Connection reset by peer`.

The module owns the whole exchange: the `Sec-MS-GEC` v2 token (a CS64 checksum
plus an adjusted SHA-256 over the Windows tick count snapped to a five-minute
window, paired with the `2-` `Sec-MS-GEC-Version` prefix), the `speech.config`
and SSML frames, and the binary audio frames, whose payload starts after a
big-endian header length. The transport is a direct socket, an HTTP `CONNECT`
tunnel or a SOCKS5 connection depending on the resolved proxy.

`src-tauri/src/net.rs` owns proxy resolution. `ProxyMode::Auto` reads the proxy
environment variables and then, on macOS and Windows, the system network settings — a packaged
app launched from Finder inherits no shell environment, so the pane is where a
real user's proxy usually lives. `Manual` is the only mode that can work on
Android, which has neither source to inherit from. The mode reaches the backend
through `TtsStreamArgs`, is mirrored for non-React callers in
`src/shared/state/network-runtime.ts`, and is edited in the Network settings tab.

The token algorithm lives alone in `src-tauri/src/sec_ms_gec_v2.rs` because it
is a port of edge-tts's LGPL-3.0 `drm.py`, unlike the rest of the project (MIT).
Keep its header and keep unrelated code out of it; the licence texts in
`public/licenses/` ship with the app and open from Settings → About. The token
depends on the time, so a 403 also adopts the server's clock from the `Date`
header and retries once if that changes the token.

Two guards wrap synthesis. `EDGE_CONNECT_TIMEOUT` covers a connection that is
dropped rather than refused, and a `catch_unwind` turns any panic into an
error — without it a panicking worker abandons the command's future and the UI
spins forever instead of reporting anything.

`run()` installs the rustls `CryptoProvider` explicitly. rustls refuses to
guess when the graph offers more than one, and the failure is a panic deep
inside whichever worker first builds a `ClientConfig`.

### Dictionary Data Contract

The dictionary consumes the `distribution_entry_v5` contract of
`ahpxex/open-dictionary` (release v2.0 and later):

- The release ships `distribution.sqlite.gz` (a gzip-compressed SQLite
  artifact) plus `SHA256SUMS.txt`. There are no per-word JSON files anymore.
- The extracted `distribution.sqlite` lives in the dictionary cache
  directory. Lookups go through the Rust command `dictionary_query`, which
  matches `normalized_headword` (lowercased input) via the
  `(headword_language_code, normalized_headword)` index and returns the full
  `entries.document_json` product row.
- User-generated (LLM) entries are stored separately in
  `user_dictionary.sqlite` in the same directory, so re-downloading the
  dictionary never touches user data. Lookups fall back to it when the
  distributed dictionary misses.
- TypeScript types for the contract live in `src/shared/types/dictionary.ts`
  (`DictionaryEntry`, `DictionaryLookupResult`, ...). Rendering helpers
  (pronunciation aggregation, rare-meaning folding with the contract's
  "never leave an entry empty" fallback rule, relation grouping) live in
  `src/shared/lib/dictionary-entry.ts`.
- The distribution lists pos groups alphabetically and splits a part of
  speech by etymology. The entry page does not show that order:
  `organizeSections` merges groups into one section per part of speech
  (continuous sense numbers) and orders sections by core, then common sense
  count, proper names always last. The page reads header → glance (core then
  common glosses per section, `glanceForSections`) → sections → study
  material (memory hook, notes, etymology) → comparisons. Navigation lives in
  `entry-navigation.tsx`: `EntryFrame` always gives an entry a sticky table
  of contents in a side column, at every width. From `md` up it shows full
  labels and the page widens by the column, so the text keeps its measure;
  on phones it narrows to a thumb index of single characters (形 名 动 …,
  学, 辨). There is deliberately no top navigation bar. The streaming preview keeps the same
  order so completion does not rearrange the page. Example sentences mark the
  headword and its forms via `highlightTerms`; the contract has no
  collocation field, so collocations cannot be marked yet.
- LLM generation (`src/shared/services/llm-service.ts`) produces only
  explanatory fields; the full v5 envelope is assembled deterministically in
  code. User entries may carry an app-level `comparisons` extension field
  that distributed entries never have.
- Generation runs through the Vercel AI SDK (`ai` + `@ai-sdk/openai`) with
  `generateObject` and a zod schema, against whatever OpenAI-compatible
  endpoint the user configures. The schema deliberately avoids string
  `.min()`, because the resulting `minLength` is rejected by OpenAI's strict
  structured outputs; blank values are filtered out during assembly instead.

### GitHub Service

`src/shared/services/github-service.ts` provides functions to fetch dictionary releases from GitHub:

- `getLatestDictionaryRelease()`: Fetches the latest release carrying
  `distribution.sqlite.gz` from `ahpxex/open-dictionary`
- `getAllDictionaryReleases()`: Fetches all releases containing the dictionary artifact
- Returns: version, download URL, file size, publication date, and the
  `SHA256SUMS.txt` URL when published
- Uses GitHub's public API (no authentication required)

### Download Service

The app includes a comprehensive download service with progress tracking and retry logic:

**Backend (Rust)**: `src-tauri/src/download.rs`

- `download_file` command: Downloads files with progress tracking and automatic retries
- `extract_gzip` command: Verifies the archive against an expected SHA-256
  (when provided) and decompresses it with progress feedback; writes to a
  `.part` file and renames atomically, then deletes the archive
- `fetch_text_file` command: Fetches small text assets (checksum manifests)
  through Rust so release downloads never depend on webview CORS
- Event emissions: `download-progress`, `download-complete`, `download-error`, `download-retry`, `verify-progress`, `extract-progress`, `extract-complete`
- Exponential backoff for retries (2^attempt seconds between attempts)
- Configurable max retries (default: 3)

**Frontend (React)**:

- **Types**: `src/shared/types/download.ts` - TypeScript interfaces for download operations
- **Service**: `src/shared/services/download-service.ts` - Wrapper for Tauri commands with event listeners
- **Planner**: `src/shared/services/dictionary-download.ts` -
  `planDictionaryDownload(cachePath)` resolves the latest release, fetches
  and parses the checksum manifest, and returns ready-to-use
  `DownloadOptions`
- **Hook**: `src/shared/hooks/use-download.ts` - React hook for managing download state
- **Component**: `src/shared/components/download-dialog.tsx` - Dialog with progress UI

**Usage Pattern** (see `src/features/settings/components/dictionary-tab.tsx`):

```typescript
import { useState } from "react";
import { DownloadDialog } from "@/shared/components/download-dialog";
import { planDictionaryDownload } from "@/shared/services/dictionary-download";
import type { DownloadOptions } from "@/shared/types/download";

const [dialogOpen, setDialogOpen] = useState(false);
const [options, setOptions] = useState<DownloadOptions | null>(null);

// Trigger download from GitHub
const handleDownload = async () => {
  const { options } = await planDictionaryDownload(cachePath, {
    onComplete: (result) => console.log("Downloaded:", result.filePath),
    onExtractComplete: () => console.log("Extraction complete!"),
  });
  setOptions(options);
  setDialogOpen(true);
};

// Render dialog
<DownloadDialog
  open={dialogOpen}
  onOpenChange={setDialogOpen}
  downloadOptions={options}
  onSuccess={() => console.log("All done!")}
/>;
```

**Features**:

- Real-time progress tracking (bytes downloaded, percentage)
- Automatic retry with exponential backoff
- SHA-256 verification against the release's checksum manifest
- Gzip extraction with progress bar and atomic rename
- Localized UI (English/Chinese)
- Error handling with user-friendly messages
- Non-dismissible dialog during active download/verification/extraction

### UI Patterns

- **Components**: shadcn/ui (Radix UI primitives) with Tailwind CSS
- **Styling**: Tailwind v4 with data attributes for theming
  - Theme mode: Handled by next-themes (class-based: `.dark`)
  - Accent color: DOM attribute `data-accent="blue|purple|green|orange|rose"`
- **Forms**: react-hook-form with zod validation
- **Routing**: React Router v7 (hash-based for Tauri compatibility)

## Key Conventions

### Path Aliases

- Use `@/` for absolute imports from `src/` (configured in tsconfig.json)
- Example: `import { Button } from "@/components/ui/button"`

### Settings Updates

Always use the provided update functions from `useSettings()`:

```typescript
const { settings, updateTheme, updateLanguage } = useSettings();
// ✓ Correct
updateLanguage("zh");
// ✗ Wrong - bypasses sync
setSettings({ ...settings, language: "zh" });
```

### Adding New Translations

1. Add keys to both `src/shared/locales/en/translation.json` and `zh/translation.json`
2. Use structured namespace keys: `"feature.component.element"`
3. For dynamic values use interpolation: `t("key", { count: 5 })`

### Feature Organization

Each feature module should contain:

- `index.tsx` - Main page component (exported as `*Page`)
- `components/` - Feature-specific components
- `hooks/` - Feature-specific hooks (optional)

## Important Technical Details

### Lazy Loading

Main features are lazy-loaded via React Router:

```typescript
const MainPage = lazy(() =>
  import("@/features/main").then((m) => ({ default: m.MainPage }))
);
```

### Storage Keys

- Settings: `"aictionary-settings"` (localStorage via Jotai)
- Theme: `"aictionary-theme"` (localStorage via next-themes)

### TypeScript Strictness

- Strict mode enabled
- No unused locals/parameters allowed
- All settings types defined in `src/shared/types/settings.ts`

### Native networking and corpus frequency

- Network settings include an optional PEM CA bundle. `net.rs` adds it to the
  normal trust roots for HTTP and Edge WebSocket TLS; hostname verification stays
  enabled. `native-fetch.ts` and `http.rs` preserve streaming and cancellation for
  AI and GitHub requests. Downloads and Anki receive the same certificate setting.
  Desktop updater packages still use the system certificate store.
- AnkiConnect requests use `anki_request` in Rust, avoiding WebView CORS and
  mixed-content restrictions. Anki connections always bypass outbound proxies.
- Anki translates its stock note types and their fields ("Basic" is 问答题 with
  正面/背面 in Chinese), so `anki-service.ts` never assumes one exists. It saves
  to the app's own `AIctionary` note type, else to a `Basic` with Front/Back
  (Anki finds duplicates within one note type, so existing users stay there),
  else it creates `AIctionary`. Failures a user can fix are `AnkiError` codes,
  translated under `main.word_summary.anki_errors`.
- `dictionary_suggest` queries the existing distribution/user lookup indexes for
  literal prefixes, with an eight-result limit. Search supports arrow keys,
  Enter, Escape, and IME composition.
- `word_frequency` reads a separately versioned wordfreq English SQLite database.
  Data and full attribution live under `src-tauri/data`; regenerate it with
  `scripts/build-word-frequency.py`. Never write frequency into v5 dictionary
  entries or confuse corpus frequency with the user's lookup history.

Relevant regression checks: `bun run build`, `bun test tests`, and
`cargo test --manifest-path src-tauri/Cargo.toml --lib --locked`.
The ignored Edge test reaches the live Microsoft service and must be run
explicitly with an appropriate proxy. Windows host behavior and real Anki
card receipt require those applications/platforms; a local fixture is not
proof of either.
