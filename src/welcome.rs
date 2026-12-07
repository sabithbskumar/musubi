//! Starter notes for a brand-new, empty vault.

use crate::vault::Vault;

const WELCOME: &str = r#"# Welcome to Musubi

A fast, native notes app for a folder of plain **markdown** files. It doesn't use a webview: the UI is drawn on the GPU with egui.

## Get started
- [ ] Press `Ctrl+O` and type to jump to any note
- [ ] Press `Ctrl+N` to create a note, then type its name in the title
- [ ] Type `[[` to link to another note, e.g. [[Shortcuts]]
- [ ] Press `Ctrl+E` to switch between editing and reading
- [x] Open this vault

## Links
Link to notes with double brackets: [[Shortcuts]], or give the link a label: [[Ideas/Project ideas|my ideas]].
Linking to a note that doesn't exist yet, like [[Someday]], creates it when you click the link.
Each note's **backlinks** are listed in the right panel.

Tags work too: #getting-started #rust

> [!tip] Plain files
> Your notes are plain `.md` files in this folder. Edit them in any other editor and
> Musubi picks up the changes right away.

> [!example]- Callouts fold too
> Start a quote with `[!note]`, `[!warning]`, `[!question]` and friends. A `-` after it starts the callout folded.

## Embeds
Put `!` in front of a link to show the note or picture in place. Images can be `![[photo.png]]` or `![alt](path/photo.png)`; add `|300` to set a width.

![[Ideas/Project ideas]]

## Formatting
*Italic*, **bold**, ~~strikethrough~~, ==highlight==, `inline code` and [external links](https://www.rust-lang.org).

```rust
fn main() {
    println!("hello, notes");
}
```

| Feature        | Shortcut     |
|----------------|--------------|
| Quick switcher | Ctrl+O       |
| Search         | Ctrl+Shift+F |
| Graph view     | Ctrl+G       |

Math is written in LaTeX: the area of a circle is $A = \pi r^2$, and

$$
\sum_{k=1}^{n} k = \frac{n(n+1)}{2}
$$

---
Press `Ctrl+G` to open the graph view. Middle-click a link to open it in a new tab.
"#;

const SHORTCUTS: &str = r#"# Shortcuts

| Action | Keys |
|---|---|
| Quick switcher (find or create) | Ctrl+O |
| Command palette | Ctrl+P |
| Home dashboard | Ctrl+Shift+H |
| Focus mode | Ctrl+. (Esc to exit) |
| New note | Ctrl+N |
| Today's daily note | Ctrl+D |
| Toggle edit / read | Ctrl+E |
| Search all notes | Ctrl+Shift+F |
| Graph view | Ctrl+G |
| Save now (autosave is always on) | Ctrl+S |
| Back / forward | Alt+Left / Alt+Right |
| New tab / close tab | Ctrl+T / Ctrl+W |
| Next / previous tab | Ctrl+Tab / Ctrl+Shift+Tab |
| Reopen closed tab | Ctrl+Shift+T |
| Insert template | Alt+T |
| Toggle sidebar | Ctrl+\ |
| Bold / italic / link selection | Ctrl+B / Ctrl+I / Ctrl+K |
| Follow link in editor | Ctrl+Click |
| Zoom text | Ctrl+= / Ctrl+- (Ctrl+0 resets) |

Back to [[Welcome]]. #reference
"#;

const DAILY_TEMPLATE: &str = r#"# {{date:dddd, MMMM Do}}

## Tasks
- [ ] 

## Notes

"#;

const IDEAS: &str = r#"# Project ideas

- A tiny CLI that turns this vault into a static site
- Spaced repetition from `#flashcard` tags
- See also [[Welcome]] and [[Shortcuts]]

#ideas
"#;

pub fn seed(vault: &mut Vault) {
    let _ = vault.create_note("Welcome.md", WELCOME);
    let _ = vault.create_note("Shortcuts.md", SHORTCUTS);
    let _ = vault.create_note("Ideas/Project ideas.md", IDEAS);
    let _ = vault.create_note("Templates/Daily.md", DAILY_TEMPLATE);
}
