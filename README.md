# Hearty VS Utility

Lightweight **Rust LSP-powered** VS Code extension for React (`tsx`/`jsx`) and CSS/SCSS workflows.

## Architecture

- **Rust Language Server (`server/`)**: Native `tower-lsp` stdio server handling JSX tag scanning, Hangul IME typo recovery, CSS/SCSS Modules indexing, and CSS custom property resolution with UTF-16 LSP position mapping and mtime/size disk caching.
- **Thin VS Code Client (`src/extension.ts`)**: Launches `hearty-vs-utility-server` via `vscode-languageclient` with minimal overhead.

## Features

### 1. JSX/TSX Linked Tag Editing + Hangul IME Recovery
- **Linked Tag Editing**: Edit matching opening and closing JSX/TSX tags together, including dotted member expressions (`<Foo.Bar>`).
- **Hangul IME Resilience**: Returns an explicit `wordPattern` and uses a Hangul-tolerant JSX tag scanner so accidental Korean jamo/syllable input (e.g., `<divㄱ>`, `<얖>`) does not break linked tag editing.
- **Hangul Tag Diagnostics & Quick Fix**: Warns when a JSX tag name contains Hangul characters and offers Quick Fixes to strip stray Hangul (`<divㄱ>` → `<div>`) or convert Korean 2-beolsik input back to English (`<얖>` → `<div>`, `<넴ㅜ>` → `<span>`), updating both opening and closing tags atomically.

### 2. CSS / SCSS Modules
- **Go to Definition / Peek Definition / Implementation**: Jump from `styles.Root` or `styles["Root"]` directly to the local class in `*.module.scss`, `*.module.sass`, or `*.module.css` via the actual import path.
- **Completion**: Autocomplete class names on `styles.`, `styles["…"`, `styles['…'`, and `styles[`.
- **Hover**: Preview the owning file, line number, and selector line on hover.
- **Diagnostics**: Warns on static `styles.Class` accesses missing from the imported CSS Module, and automatically refreshes open React documents when the CSS Module file is saved or modified.

### 3. CSS Custom Properties (`--var`)
- **Go to Definition**: Jump from `var(--token)` or inline style strings (`"--token"`, `'--token'`, `` `--token` ``) to `--token: …;` definitions across workspace `*.scss` and `*.css` files, with fallback to sibling TSX/TS runtime setters (`style={{ "--token": … }}`).
- **Completion**: Autocomplete `--var` names with values and source filenames across `scss`, `css`, `typescriptreact`, and `javascriptreact` files.
- **Low Overhead**: Unopened stylesheets are read directly from disk in Rust with mtime/size caching rather than loading workspace stylesheets into VS Code's editor model.

## Build & Test

```bash
# Install VS Code client dependencies & compile client
bun install
bun run compile

# Test & build the Rust LSP server
bun run test:server
bun run build:server
```

## Configuration

- `heartyVsUtility.serverPath`: Optional custom path to the `hearty-vs-utility-server` binary. When empty, the extension checks `bin/`, `server/target/release/`, `server/target/debug/`, and `PATH`.

## License

MIT
