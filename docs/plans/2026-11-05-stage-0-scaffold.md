# Stage 0 — Project Scaffold Implementation Plan

**Goal:** A buildable, tested, licensed Tauri 2 workspace that opens an empty ChampTKD window with a working Russian/English switch and produces Windows installers in CI.

**Architecture:** One Cargo workspace. Pure-logic library crates (`champ-core`, `champ-bout`) know nothing about UI, files or network; `champ-store` owns SQLite; the Tauri app in `apps/desktop` is a thin shell that wires crates to a React UI. Later stages add `champ-rachok` (serial adapter) and `champ-sync` (hub and mat) as further crates.

**Tech Stack:** Rust (stable, pinned by `rust-toolchain.toml`), Tauri 2, React + TypeScript + Vite, i18next, Vitest, `tracing`, `cargo-deny`, GitHub Actions on `windows-latest`. Use the latest stable release of each at execution time and commit the lockfiles (`Cargo.lock`, `package-lock.json`).

**Spec:** `docs/specs/2026-11-05-champtkd-design.md` (sections 2, 4.4, 8, 10, 12, 15). The spec is in Russian; code, comments, commit messages and identifiers are in English; user-facing strings live only in translation files.

## Global Constraints

- License: Apache-2.0. Every dependency must have an Apache-2.0-compatible license; no GPL, AGPL or LGPL. Root has `LICENSE` and `NOTICE`.
- Platform: Windows 10 and 11, both `x86_64-pc-windows-msvc` and `i686-pc-windows-msvc`.
- The app must start on a laptop that has been offline for months: the installer carries the WebView2 offline installer; nothing is downloaded at install or launch.
- `legacy/original/` is never committed and never read by the build. Do not copy any legacy asset (sounds, images, templates) into the product.
- No personal data in the repository: fixtures use invented names only.
- UI languages: Russian (default) and English, switchable without restart. No user-facing string in source code outside `apps/desktop/ui/src/locales/`.
- Logs are rotated and size-capped.
- Library crates carry `#![forbid(unsafe_code)]`.
- Target for mat mode: 4 GB RAM, HDD, integrated graphics. Do not add heavy UI dependencies in this stage.

## Review Focus

1. Windows user profile path contains Cyrillic or spaces (for example `C:\Users\Сергей Иванов\`): settings and logs must still load and save. Test in Task 2.
2. Settings file is corrupt, empty or from a newer version: the app starts with defaults and keeps the bad file as `settings.json.bad` instead of crashing. Test in Task 2.
3. The app is launched twice: the second launch focuses the existing window and exits. Verified in Task 3.
4. A translation key exists in one language but not the other: the build fails rather than showing a raw key. Test in Task 4.
5. Log directory grows without bound over a long tournament: total size stays under the cap. Test in Task 2.

## File Structure

```
Cargo.toml                      workspace manifest
rust-toolchain.toml             pinned stable toolchain, both Windows targets
deny.toml                       cargo-deny license allowlist
LICENSE, NOTICE
crates/
  champ-core/                   domain rules (stage 1 fills it)
  champ-bout/                   bout engine, judging-device trait (stage 2a fills it)
  champ-store/                  SQLite persistence (stage 1 starts using it)
apps/desktop/
  src-tauri/
    Cargo.toml, tauri.conf.json, build.rs
    src/main.rs                 entry point, single-instance, window setup
    src/settings.rs             Settings load/save
    src/logging.rs              rotating file logger
    src/commands.rs             Tauri commands exposed to the UI
  ui/
    package.json, vite.config.ts, tsconfig.json, index.html
    src/main.tsx, src/App.tsx
    src/i18n.ts
    src/locales/ru.json, src/locales/en.json
    src/api.ts                  typed wrappers over Tauri `invoke`
    src/components/LanguageSwitch.tsx
    src/__tests__/
.github/workflows/ci.yml
```

---

### Task 1: Workspace, crates and licensing

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `deny.toml`, `LICENSE`, `NOTICE`
- Create: `crates/champ-core/{Cargo.toml,src/lib.rs}`, `crates/champ-bout/{Cargo.toml,src/lib.rs}`, `crates/champ-store/{Cargo.toml,src/lib.rs}`
- Modify: `.gitignore` (append `target/`, `node_modules/`, `dist/`, `apps/desktop/src-tauri/gen/`)
- Modify: `README.md` (add "Сборка" section: prerequisites, `cargo test --workspace`, `npm ci`, `npm run tauri dev`)

**Interfaces:**
- Produces: workspace members `champ-core`, `champ-bout`, `champ-store`; each exports `pub const CRATE_NAME: &str` equal to its package name (placeholder so each crate has a test until later stages add real API).

- [ ] **Step 1: Write the failing tests** — in each crate's `src/lib.rs`:

```rust
#[cfg(test)]
mod tests {
    #[test]
    fn crate_name_matches_package() {
        assert_eq!(super::CRATE_NAME, env!("CARGO_PKG_NAME"));
    }
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test --workspace`. Expected: compile error, `CRATE_NAME` not found.
- [ ] **Step 3: Implement** — add `#![forbid(unsafe_code)]` and `pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");` to each crate. Workspace `Cargo.toml` uses `resolver = "2"` and `[workspace.package]` with `license = "Apache-2.0"`, `edition = "2021"`, `version = "0.1.0"`; member crates inherit these. `rust-toolchain.toml`: `channel = "stable"`, `components = ["rustfmt", "clippy"]`, `targets = ["x86_64-pc-windows-msvc", "i686-pc-windows-msvc"]`.
- [ ] **Step 4: Add licensing** — `LICENSE` is the unmodified Apache License 2.0 text. `NOTICE` contains exactly:

```
ChampTKD
Copyright 2026 The ChampTKD Authors

This product is an independent rewrite. It contains no code, firmware,
sounds, images or templates from the legacy "ТВД" system.
```

`deny.toml` `[licenses]` allow list: `Apache-2.0`, `MIT`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Zlib`, `Unicode-3.0`, `Unicode-DFS-2016`, `MPL-2.0`, `CC0-1.0`, `BSL-1.0`, `0BSD`. Anything else fails the check. If a Tauri dependency needs a license not on this list, stop and report it instead of widening the list.

- [ ] **Step 5: Verify** — `cargo test --workspace` → 3 passed. `cargo fmt --all --check` → no output. `cargo clippy --workspace --all-targets -- -D warnings` → no warnings. `cargo deny check licenses` → `licenses ok`.
- [ ] **Step 6: Commit** — `chore: cargo workspace, base crates, Apache-2.0 licensing`

---

### Task 2: Settings and logging

**Files:**
- Create: `apps/desktop/src-tauri/Cargo.toml`, `apps/desktop/src-tauri/src/settings.rs`, `apps/desktop/src-tauri/src/logging.rs`
- Modify: `Cargo.toml` (add `apps/desktop/src-tauri` to workspace members)

**Interfaces:**
- Produces:

```rust
// settings.rs
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Settings { pub schema: u32, pub language: Language }
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language { Ru, En }
impl Default for Settings { /* schema: 1, language: Language::Ru */ }
pub const SETTINGS_SCHEMA: u32 = 1;
pub fn load(dir: &std::path::Path) -> Settings;                     // never fails
pub fn save(dir: &std::path::Path, s: &Settings) -> std::io::Result<()>; // atomic: write temp, rename

// logging.rs
pub const LOG_MAX_FILES: usize = 10;
pub const LOG_MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
pub fn init(dir: &std::path::Path) -> std::io::Result<LogGuard>;    // hold LogGuard for process lifetime
pub fn prune(dir: &std::path::Path) -> std::io::Result<()>;         // delete oldest beyond LOG_MAX_FILES
```

- [ ] **Step 1: Write the failing tests** in `settings.rs` and `logging.rs` (use the `tempfile` dev-dependency):

```rust
#[test] fn load_missing_file_gives_defaults() {
    let d = tempfile::tempdir().unwrap();
    assert_eq!(load(d.path()), Settings::default());
}
#[test] fn save_then_load_round_trips() {
    let d = tempfile::tempdir().unwrap();
    let s = Settings { schema: SETTINGS_SCHEMA, language: Language::En };
    save(d.path(), &s).unwrap();
    assert_eq!(load(d.path()), s);
}
#[test] fn corrupt_file_gives_defaults_and_is_kept_as_bad() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("settings.json"), b"{not json").unwrap();
    assert_eq!(load(d.path()), Settings::default());
    assert!(d.path().join("settings.json.bad").exists());
}
#[test] fn empty_file_gives_defaults() { /* zero-byte settings.json → Settings::default() */ }
#[test] fn newer_schema_gives_defaults_and_is_kept_as_bad() { /* {"schema":999,"language":"en"} */ }
#[test] fn works_in_cyrillic_path_with_spaces() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("Сергей Иванов").join("ChampTKD");
    std::fs::create_dir_all(&p).unwrap();
    let s = Settings { schema: SETTINGS_SCHEMA, language: Language::En };
    save(&p, &s).unwrap();
    assert_eq!(load(&p), s);
}
// logging.rs
#[test] fn prune_keeps_at_most_max_files() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..25 { std::fs::write(d.path().join(format!("champtkd.{i:03}.log")), b"x").unwrap(); }
    prune(d.path()).unwrap();
    assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), LOG_MAX_FILES);
}
#[test] fn init_works_in_cyrillic_path() { /* init(dir "Журналы турнира") returns Ok and creates a .log file */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champtkd-desktop`. Expected: compile errors for missing items.
- [ ] **Step 3: Implement `settings.rs`** — file name `settings.json`. `load` returns defaults on any error; on parse failure or `schema > SETTINGS_SCHEMA` it renames the file to `settings.json.bad` (overwriting an older `.bad`) and logs a warning.
- [ ] **Step 4: Implement `logging.rs`** — `tracing` + `tracing-appender`; file prefix `champtkd`, suffix `log`; a new file when the current one exceeds `LOG_MAX_FILE_BYTES`; `init` calls `prune`. Package name of this crate is `champtkd-desktop`.
- [ ] **Step 5: Verify** — `cargo test -p champtkd-desktop` → all passed; clippy clean.
- [ ] **Step 6: Commit** — `feat(desktop): settings with safe fallback, rotating logs`

---

### Task 3: Tauri shell window

**Files:**
- Create: `apps/desktop/src-tauri/{tauri.conf.json,build.rs,src/main.rs,src/commands.rs}`, `apps/desktop/src-tauri/capabilities/default.json`, `apps/desktop/src-tauri/icons/` (generated placeholder icon, not a legacy asset)
- Create: `apps/desktop/ui/{package.json,vite.config.ts,tsconfig.json,index.html,src/main.tsx,src/App.tsx,src/api.ts}`

**Interfaces:**
- Consumes: `settings::{load, save, Settings, Language}`, `logging::init` from Task 2.
- Produces Tauri commands (names are the contract with the UI):

```rust
#[tauri::command] fn get_settings(state: tauri::State<AppState>) -> Settings;
#[tauri::command] fn set_language(state: tauri::State<AppState>, language: Language) -> Result<Settings, String>;
#[tauri::command] fn app_version() -> String;   // env!("CARGO_PKG_VERSION")
```

and their typed wrappers in `ui/src/api.ts`:

```ts
export type Language = "ru" | "en";
export interface Settings { schema: number; language: Language }
export function getSettings(): Promise<Settings>;
export function setLanguage(language: Language): Promise<Settings>;
export function appVersion(): Promise<string>;
```

- [ ] **Step 1: Write the failing test** in `commands.rs` — command logic lives in plain functions taking a directory so it is testable without a running Tauri app:

```rust
#[test] fn set_language_persists() {
    let d = tempfile::tempdir().unwrap();
    let s = set_language_in(d.path(), Language::En).unwrap();
    assert_eq!(s.language, Language::En);
    assert_eq!(settings::load(d.path()).language, Language::En);
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champtkd-desktop set_language_persists` → compile error.
- [ ] **Step 3: Implement** — `pub fn set_language_in(dir: &Path, language: Language) -> Result<Settings, String>`; the `#[tauri::command]` functions delegate to it using the app config directory. `tauri.conf.json`: `productName` `ChampTKD`, `identifier` `org.champtkd.app`, one window labelled `main` titled `ChampTKD`, 1280×800, min 1024×700; bundle target `nsis`; `bundle.windows.webviewInstallMode` = `{ "type": "offlineInstaller" }`; `bundle.windows.nsis.languages` = `["Russian", "English"]`. Add `tauri-plugin-single-instance`: a second launch un-minimises and focuses `main`. `main.rs` initialises logging in the app log directory before building the app and installs a panic hook that logs the panic. The UI at this point renders the text `ChampTKD` and the version from `appVersion()`.
- [ ] **Step 4: Verify automatically** — `cargo test -p champtkd-desktop` → passed; in `apps/desktop/ui`: `npm ci && npm run build` → exits 0.
- [ ] **Step 5: Verify by hand** — `npm run tauri dev` from `apps/desktop`: a window titled `ChampTKD` opens showing the version; launching the built exe a second time focuses the first window and no second window appears; a `champtkd*.log` file exists in the app log directory. Record the result in the commit body.
- [ ] **Step 6: Commit** — `feat(desktop): Tauri shell, single instance, settings commands`

---

### Task 4: Language switch

**Files:**
- Create: `apps/desktop/ui/src/i18n.ts`, `apps/desktop/ui/src/locales/{ru.json,en.json}`, `apps/desktop/ui/src/components/LanguageSwitch.tsx`
- Create: `apps/desktop/ui/src/__tests__/{locales.test.ts,LanguageSwitch.test.tsx}`
- Modify: `apps/desktop/ui/src/App.tsx`, `apps/desktop/ui/package.json` (scripts `test`, `lint`, `typecheck`)

**Interfaces:**
- Consumes: `getSettings`, `setLanguage` from `api.ts`.
- Produces: `initI18n(language: Language): Promise<void>`; component `<LanguageSwitch />`; translation keys `app.title`, `app.version`, `language.label`, `language.ru`, `language.en`.

Exact copy:

| Key | ru | en |
|---|---|---|
| `app.title` | `ChampTKD` | `ChampTKD` |
| `app.version` | `Версия {{version}}` | `Version {{version}}` |
| `language.label` | `Язык` | `Language` |
| `language.ru` | `Русский` | `Русский` |
| `language.en` | `English` | `English` |

- [ ] **Step 1: Write the failing tests**

```ts
// locales.test.ts
import ru from "../locales/ru.json"; import en from "../locales/en.json";
const keys = (o: object, p = ""): string[] =>
  Object.entries(o).flatMap(([k, v]) => typeof v === "object" ? keys(v, `${p}${k}.`) : [`${p}${k}`]);
test("ru and en have identical key sets", () => {
  expect(keys(ru).sort()).toEqual(keys(en).sort());
});
test("no empty translations", () => {
  for (const o of [ru, en]) for (const k of keys(o)) expect(k.split(".").reduce((a: any, p) => a[p], o)).not.toBe("");
});

// LanguageSwitch.test.tsx  (mock "../api")
test("starts in Russian and switches to English, persisting the choice", async () => {
  getSettings.mockResolvedValue({ schema: 1, language: "ru" });
  setLanguage.mockResolvedValue({ schema: 1, language: "en" });
  render(<App />);
  expect(await screen.findByText("Язык")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "English" }));
  expect(setLanguage).toHaveBeenCalledWith("en");
  expect(await screen.findByText("Language")).toBeInTheDocument();
});
test("if saving fails the UI stays in the previous language", async () => {
  getSettings.mockResolvedValue({ schema: 1, language: "ru" });
  setLanguage.mockRejectedValue("disk full");
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: "English" }));
  expect(await screen.findByText("Язык")).toBeInTheDocument();
});
```

- [ ] **Step 2: Run to verify failure** — `npm test` in `apps/desktop/ui` → fails, modules not found.
- [ ] **Step 3: Implement** — i18next + react-i18next, resources bundled (no HTTP backend), `fallbackLng: "ru"`, and `saveMissing`/`missingKeyHandler` that throws in test and dev builds. `LanguageSwitch` renders two buttons named by `language.ru` and `language.en`; the active one has `aria-pressed="true"`. `App` loads settings, calls `initI18n`, then renders title, version and the switch. ESLint rule or a simple test that fails when a `.tsx` file under `src/` (outside `__tests__` and `locales`) contains a Cyrillic string literal.
- [ ] **Step 4: Verify** — `npm test` → all passed; `npm run typecheck` and `npm run lint` → clean.
- [ ] **Step 5: Verify by hand** — `npm run tauri dev`: switch to English, close the app, reopen: it opens in English.
- [ ] **Step 6: Commit** — `feat(ui): Russian/English switch with persisted choice`

---

### Task 5: Continuous integration and installers

**Files:**
- Create: `.github/workflows/ci.yml`

**Interfaces:**
- Consumes: everything above.
- Produces: on every push and pull request, a green or red check; on success, two installer artifacts named `ChampTKD-x64-setup` and `ChampTKD-x86-setup`.

- [ ] **Step 1: Write the workflow** — runner `windows-latest`. Job `check`: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`; `cargo deny check licenses`; in `apps/desktop/ui`: `npm ci`, `npm run lint`, `npm run typecheck`, `npm test`. Job `build` (needs `check`), matrix `target: [x86_64-pc-windows-msvc, i686-pc-windows-msvc]`: `npm run tauri build -- --target ${{ matrix.target }}`; upload the NSIS `*-setup.exe`. Cache Cargo and npm. No secrets, no code signing in this stage.
- [ ] **Step 2: Verify** — push the branch; both jobs green; download each artifact and confirm the file name ends with `-setup.exe` and its size is above 100 MB (the offline WebView2 installer is inside). If the size is far smaller, `webviewInstallMode` did not take effect — fix before continuing.
- [ ] **Step 3: Verify by hand** — install the x64 artifact on a Windows machine with networking disabled: installation completes and the app opens.
- [ ] **Step 4: Commit** — `ci: checks and Windows installers for x64 and x86`

---

## Done when

- `cargo test --workspace` and `npm test` pass locally and in CI.
- CI produces x64 and x86 installers that install and start with networking disabled.
- The window shows the app name and version, switches between Russian and English, and remembers the choice.
- `cargo deny check licenses` passes.
- `git status` shows nothing from `legacy/original/` staged or tracked.
