# TUI Focus Reader

Read a long AI reply without rearranging your terminal. Press your **tmux prefix**, then **v**. Press **f** to center one paragraph at a time. Hit **q** to get back to work.

![Reader opening a narrow tmux pane, rendering Markdown, and moving focus from text to code](docs/reader.gif)

[Watch the 23-second demo](docs/reader.mp4) · [View a screenshot](docs/reader.png) · [Try the sample](docs/example.md)

## Why I built this

I started learning to code with AI tools already in my terminal. When an agent changes something, I want to understand why it works and what could break. That means a lot of reading.

I also love squeezing one more tmux pane onto my laptop. Eventually I had enough room for the editor, tests and chat, but barely enough room to read the answer. I built Reader so I could keep my layout and still slow down for the explanation.

## Quick start for Linux

You need [Rust](https://rustup.rs) 1.88 or newer with Cargo. On Ubuntu or Debian, install the system libraries and Kitty with this command.

```sh
sudo apt install git build-essential libmd4c0 libjson-c5 libsqlite3-0 kitty
```

Clone the project and try the sample.

```sh
git clone https://github.com/SauravSinghChandel/tui-focus-reader.git
cd tui-focus-reader
./install.sh
~/.local/bin/reader --float docs/example.md
```

Press **f**, then **j** and **k**. Press **?** for help.

- **Using tmux?** The installer adds **prefix → v** if available. The default tmux prefix is **Ctrl+B**. The demo uses **Ctrl+Space**. Existing configs are backed up before edits.
- **No tmux?** Run `reader --window notes.md` or `git diff | reader`. Use `./install.sh --standalone` to skip all desktop and tmux config changes.
- **Command missing?** Add `~/.local/bin` to your PATH or use the full path shown above.
- **Clipboard support** needs `wl-clipboard` on Wayland or `xclip` on X11.

## Pick a view

| Command | What opens |
| --- | --- |
| `reader --float file.md` | Automatic mode. Kitty starts fullscreen on recognized tiling desktops, windowed elsewhere. |
| `reader --window file.md` | A regular window. |
| `reader --fullscreen file.md` | Fullscreen Kitty. |
| `reader --pick` | A list of local chats, the current tmux pane when available, and the clipboard. |
| `reader --clipboard` | Text you copied from any app. |
| `reader README.md` | A document in your current terminal. |
| `git diff \| reader` | A snapshot of piped output. |

Reader works inside a Linux terminal without a window manager. The launcher prefers Kitty and tries other common Linux terminals if Kitty is missing. With no graphical display, the tmux shortcut uses a popup. On Hyprland, **Super+F** toggles fullscreen if that is your configured shortcut.

## Read an AI conversation

With **Codex**, **Claude Code** or **OpenCode** active in tmux, press **prefix → v**. Reader looks for the session behind that pane and opens the latest completed answer. Use **[** and **]** to move through replies, or **r** to refresh.

Reader checks the foreground process for a session ID, then compares visible text with recent messages in the same project. Matching is heuristic. If the match is unclear, choose a source. Press **s** to switch at any time.

For other tools, select **Pane + scrollback** or copy a complete response and select **Clipboard**. Some TUIs redraw the screen, so tmux may only have the visible lines. Pane snapshots open in raw mode. Press **m** for Markdown.

Reader accesses local transcripts and SQLite databases read-only. It makes no AI or network calls. The picker can show chat titles. The demo uses [sample text](docs/example.md), a separate tmux session, automated keystrokes and added captions.

## Controls

| Key | Action |
| --- | --- |
| `f` | Toggle centered focus with dimmed surroundings |
| `j` / `k`, ↓ / ↑ | Scroll or move focus. The mouse wheel also moves focus. |
| `{` / `}` | Previous / next paragraph |
| `Ctrl+D` / `Ctrl+U` | Half a page down / up |
| `Space` / `Page Up` | Page down / up |
| `g` / `G` | Start / end |
| `h` / `l` | Pan wide code, tables or raw text |
| `[` / `]` | Previous / next reply |
| `m` | Toggle Markdown / raw text |
| `/` then Enter | Search. Use `n` / `N` for next / previous matching line. |
| `s` / `r` | Choose a source / refresh |
| `y` | Copy the original reply |
| `+` / `-` | Resize the font in the dedicated Kitty window |
| `?` / `Esc` / `q` | Help / back / quit |

Adjust font size, column width, theme, dimming and startup mode in [the example config](integration/config.toml). The installed copy defaults to `~/.config/reader/config.toml`.

## Prompt for an AI agent

Copy this into your coding assistant to set up Reader.

> Install https://github.com/SauravSinghChandel/tui-focus-reader on my Linux machine. Check my desktop, terminal, Rust toolchain and available clipboard tools. Read the README and installer first. Run ./install.sh --check and check for existing tmux prefix + v bindings. Keep my current preferences and shortcuts. If there is a conflict, use --standalone and tell me how to choose a different key. Install the app, verify it with docs/example.md and show me how to enter focus mode, move between paragraphs and return to my terminal. Use the sample file for testing and leave my private chats alone.

## Development

```sh
cargo build --release --locked
cargo test --locked
python3 tests/terminal.py -v
python3 tests/benchmark.py
```

The terminal tests use Python 3 and `pexpect`, temporary sessions and simulated desktop commands. The benchmark measures first paint for a local Markdown file in a pseudo-terminal. It excludes desktop startup and session matching.
