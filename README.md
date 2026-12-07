<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/musubi-logo-dark.svg">
    <img src="docs/musubi-logo.svg" alt="Musubi" height="80">
  </picture>
</h1>

A fast, native markdown knowledge base in Rust. It doesn't use a webview or Electron:
the UI is drawn on the GPU with [egui](https://github.com/emilk/egui) (OpenGL via glow).

Your notes are plain `.md` files in a folder (a "vault"). Edit them anywhere; changes on disk show up live.

> **Early preview (0.1).** Everyday use works, but expect rough edges, and keep backups of notes
> you care about. Linux is the supported platform for now: Windows and macOS builds compile but
> haven't been tested. Bug reports are welcome.

![Musubi, reading a note, with the file tree, outline and backlinks](docs/screenshot-dark.png)

<details>
<summary>More screenshots</summary>

![Split view: source and preview side by side](docs/screenshot-split.png)
![Light theme](docs/screenshot-light.png)

</details>

## Install

### Linux, from a release

Download `musubi-<version>-x86_64-linux.tar.gz` from the releases page, unpack it, and run:

```sh
./assets/install-desktop.sh   # copies the app to ~/.local/bin and adds it to your app launcher
```

Or run `./musubi` from the unpacked folder without installing. To uninstall, delete
`~/.local/bin/musubi`, `~/.local/share/applications/musubi.desktop` and the
`musubi` icons under `~/.local/share/icons/hicolor/`.

### From source

Needs Rust 1.95 or newer. On Linux, also the Wayland and xkbcommon development files: on Debian
and Ubuntu `sudo apt install libwayland-dev libxkbcommon-dev`, on Fedora
`sudo dnf install wayland-devel libxkbcommon-devel` (Arch's packages include them).

```sh
cargo run --release                 # opens ~/Documents/Musubi (created with starter notes)
cargo run --release -- ~/my-vault   # open any folder as a vault
./assets/install-desktop.sh         # optional: add the release build to your app launcher
```

The last vault, theme, layout and open note are remembered between runs. Settings are kept in
`~/.config/musubi` and eframe's app data folder.

### Platform notes

- **Linux** (X11 and Wayland) is where the app is developed and tested.
- **Windows and macOS**: the code compiles, but nobody has run it there yet. Deleted notes go to
  the vault's `.trash` folder instead of the system trash.

## Features

- **Home**: one field to find or create a note, plus your most recent notes
- **Several vaults**: add folders with the system folder picker and switch between them in Settings → Vault. Each vault keeps its own open tabs and bookmarks
- **Command palette** (Ctrl+P): every action, fuzzy-searchable
- **Themes**: dark and light, six accent presets (red by default) or any color from a picker, and custom color schemes: `.theme` files of `key = #color` lines in `~/.config/musubi/themes` (three starters are created there: Dusk, Sepia, Frost). Setting just `background` and `text` is enough; the rest is mixed from them
- **Focus mode** (Ctrl+.): hides everything except the page
- **Motion**: animated panels, note transitions, hover feedback and a sliding mode switch. Animations only redraw while they run, so the app uses no CPU when idle

- **Editor** with markdown syntax highlighting: headings sized up, markup dimmed, links and tags colored
- **Vim keys** (optional, in Settings): normal, insert, visual and command-line modes, counts, text objects, registers, macros, and a vimrc for mappings (`~/.config/musubi/vimrc`)
- **Safe saving**: writes are atomic, and if a note changes on disk while you have unsaved edits, Musubi asks which version to keep instead of overwriting either. (A save writes a new file and renames it over the old one, keeping its permissions: a hard link to a note keeps the old text, and extended attributes aren't carried over. Symbolic links are followed and stay links.)
- **Reading view** with clickable links, tags, task checkboxes (click to toggle), tables, quotes, `==highlights==`, footnotes (click a number to jump to its text), and code blocks with syntax colors and a copy button
- **Properties**: frontmatter shows as a list of properties at the top of the reading view; click a value to edit it, right-click a name to rename or remove it, or add new ones
- **Link previews**: rest the pointer on a `[[link]]` in the reading view (or Ctrl+hover in the editor) to see the note in a pop-up
- **Find and replace** in the open note (Ctrl+F, Ctrl+H), with match case; while reading, it finds what's on the page
- **Attachments**: paste an image (saved as `Pasted image <time>.png`), paste files copied in a file manager, drop files on the window (on Wayland too: winit doesn't report Wayland drops, so `src/wayland_dnd.rs` listens for them on the window's connection), or "Insert file from disk…". They go to the attachment folder (default `attachments/`)
- **Export to PDF** from the command palette: A4 pages with embedded, subset fonts (text stays selectable), images, tables, colored code, clickable web links and page numbers. Math is printed as its LaTeX source
- **Split view**: source and live preview side by side
- **Wikilinks**: `[[Note]]`, `[[Note|alias]]`, `[[Note#Heading]]`, `[[folder/Note]]`; clicking a link to a missing note creates it
- **Link autocomplete**: type `[[` to get fuzzy suggestions (↑/↓, Enter or Tab)
- **Backlinks with context** and an outline in the right panel
- **Bookmarks**: star a note (Ctrl+Shift+B, the star by its name, or right-click it in Files); bookmarks have their own sidebar tab and show on the home page
- **Quick switcher** (Ctrl+O): fuzzy find, or Shift+Enter to create
- **Full-text search** (Ctrl+Shift+F) with highlighted snippets
- **Tags** panel (`#tag`, `#nested/tag`, frontmatter `tags:`)
- **Graph view** (Ctrl+G): force-directed, zoom/pan/drag; hovering a node highlights its neighbors
- **Rename** a note from its inline title or the file tree; `[[links]]` to it are rewritten across the vault
- **Daily notes** (Ctrl+D) in `Daily/YYYY-MM-DD.md`
- File tree with folders, context menus (new / rename / delete), natural sort. Attachments are listed too (images, PDFs, audio and video; every file with Settings → Show all file types): images open in a tab, other files in their default app, and renaming or moving one rewrites the links to it. Deleting moves to the system trash (or the vault's `.trash` folder when that isn't possible)
- Autosave, file watching, back/forward history, dark and light themes, adjustable font size

## Shortcuts

| Action | Keys |
|---|---|
| Quick switcher | Ctrl+O |
| Command palette | Ctrl+P |
| Home | Ctrl+Shift+H |
| Focus mode | Ctrl+. (Esc exits) |
| New note | Ctrl+N |
| Daily note | Ctrl+D |
| Toggle edit / read | Ctrl+E |
| Search | Ctrl+Shift+F |
| Find / replace in note | Ctrl+F / Ctrl+H |
| Bookmark note | Ctrl+Shift+B |
| Graph | Ctrl+G |
| Save now | Ctrl+S |
| Back / forward | Alt+Left / Alt+Right |
| Toggle sidebar | Ctrl+\ |
| Bold / italic / wrap in link | Ctrl+B / Ctrl+I / Ctrl+K |
| Follow link in editor | Ctrl+Click |
| Font size | Ctrl+= / Ctrl+- (Ctrl+0 resets) |

## Why it's fast

- Startup indexing reads files in parallel on all cores: 5,000 notes (20 MB) index in about 70 ms
- Markdown is parsed once per edit into a compact block tree, not on every frame
- Each preview paragraph is a single cached text layout, with links found by hit-testing
- Editor highlighting is cached by content hash
- The graph's repulsion step uses a spatial hash (~O(n)), and the simulation stops once the layout settles
- egui repaints only on input, so an idle window uses ~0% CPU

## Layout

| File | Purpose |
|---|---|
| `src/vault.rs` | Vault index: notes, link resolution, backlinks, tags, search, rename with link rewriting |
| `src/markdown.rs` | pulldown-cmark → block tree (wikilinks, tags, highlights, tasks) |
| `src/render.rs` | Block tree → egui (reading view) |
| `src/highlight.rs` | Editor syntax highlighting |
| `src/graph.rs` | Graph view |
| `src/app/` | Application state and UI: `mod.rs` (state, frame loop), `notes.rs` (open, save, rename), `editor.rs`, `page.rs`, `tabs.rs`, `files.rs` (file tree), `panels.rs`, `commands.rs` (palette, shortcuts), `pickers.rs`, `settings.rs`, `find.rs`, `links.rs`, `attach.rs`, `chrome.rs` |
| `src/home.rs` | Home page (find field, recent notes, background glow) |
| `src/widgets.rs` | Icons (via the Phosphor icon font) and animated widgets (ribbon, tree rows, cards, buttons, checkboxes) |
| `src/props.rs` | Frontmatter properties: read, and edit one key at a time |
| `src/syntax.rs` | Syntax colors for code blocks |
| `src/pdf.rs` | PDF export: page layout, font subsetting, PDF writer |
| `src/trash.rs` | Move deleted files to the system trash |
| `src/wayland_dnd.rs` | File drag and drop on Wayland |
| `src/theme.rs` | Palette built from dark/light plus an accent color, custom color schemes, and fonts (Noto Sans, bundled in `assets/fonts`) |

## Development

```sh
cargo test                                   # unit tests
cargo clippy --all-targets -- -D warnings
```

Tests that start the app write settings and trash files: point `XDG_CONFIG_HOME` and
`XDG_DATA_HOME` at a scratch folder when running them, as CI does. The README screenshots come from
the `shot_readme` test (`SHOT_DIR=out cargo test --release shot_readme`), which renders the starter
vault without a window.

Release builds come from `.github/workflows/release.yml`: pushing a tag like `v0.1.0` builds the
Linux tarball (with `THIRD-PARTY-LICENSES.txt` from `scripts/third-party-licenses.py`) and opens a
draft release.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
this project by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without
any additional terms or conditions.
