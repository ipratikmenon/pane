<img src="assets/logo.png" width="128" alt="Pane">

# Pane

A small, private web browser for Windows, with previews for Linux and Mac, written in Rust. The program is one file of a few megabytes.

**[Download](https://github.com/ipratikmenon/pane/releases)**

- **Two engines, chosen by page.** Articles, docs and news open in *press*, an engine of our own that shows a
  page in 10 to 23 MB. Everything else goes to WebView2, the engine of Microsoft Edge, which Windows brings
  along. *Servo* can be added as a third. F8 moves a site from one to the other.
- **Advertisements and trackers are blocked** in all engines, with the EasyList and EasyPrivacy filters.
- **Tabs that sleep**, tab groups, tabs at the side, reader view, extensions, saved passwords under Windows'
  own encryption, private windows that are erased when they close.
- **A tab menu** (Ctrl+Shift+A, on a Mac Shift+Cmd+A): search open and closed tabs, sort tabs into groups by site, and keep whole sets of tabs
  apart as workspaces. Closed tabs are remembered until you clear the list.
- **AI agents can use it**, if you let them, under rules they cannot change. See below.

What has been tested and what has not is in [COMPLIANCE.md](COMPLIANCE.md). Read it before you rely on Pane.

## Systems

| | Windows | Linux (preview) | Mac (preview) |
| --- | --- | --- | --- |
| Needs | Windows 10 or 11, 64-bit | GTK 4.12, WebKitGTK 6.0: Ubuntu 24.04, Debian 13, Fedora 40 or later | macOS 14 or later, Apple or Intel chip |
| Engines | press, WebView2, Servo | press, WebKitGTK | press, WebKit |
| Tabs, groups, tab menu, workspaces, tabs at the side | yes | yes | yes |
| Ads and trackers blocked, private windows | yes | yes | yes |
| Bookmarks, history, permissions, downloads | yes | yes | yes |
| AI agents, password store, extensions, reader view, side panel | yes | no | no |
| Reading engine in a locked-down process of its own | yes | no | no |

**Built on Windows 11** (64-bit), in Rust with Microsoft's C++ build tools, and tested there. The previews are built and tested by GitHub, by programs that press the
buttons. No person has used them for long yet, so please report what is wrong.

No file is signed, so Windows and macOS warn you. On a Mac, try to open Pane once, then allow it in System Settings, Privacy &
Security, "Open Anyway".

**Open to build on.** You are welcome to build on top of Pane: fork it, change it, and send ideas or changes
through issues and pull requests.

## How much it needs

All of this is about Windows. The previews were not compared with other browsers.

Memory, all processes of the browser together:

| Open | Pane | Pane, WebView2 only | Microsoft Edge |
| --- | --- | --- | --- |
| A Wikipedia article | **21 MB** | 178 MB | 234 MB |
| A chapter of the Rust book | **18 MB** | 124 MB | 184 MB |
| BBC News | **24 MB** | 211 MB | 520 MB |
| Ten Wikipedia articles in tabs | **85 MB** | 336 MB | 806 to 908 MB |
| YouTube | 331 MB | 329 MB | 438 MB |

Time from starting the program until the page is seen:

| Open | Pane | Pane, WebView2 only | Microsoft Edge |
| --- | --- | --- | --- |
| A Wikipedia article | **1.1 s** | 4.5 s | 3.8 s |
| A chapter of the Rust book | **0.8 s** | 3.6 s | 3.7 s |
| BBC News | **1.0 s** | 3.9 s | 3.0 s |
| YouTube | 4.5 s | 4.2 s | 4.5 s |

- **The gain is for pages to read.** They open in press, which runs no scripts. Sites that need the full engine
  use WebView2 and gain little. Well-known ones, like YouTube, go to it at once. For others Pane tries press first, so
  the first visit takes longer; it then remembers the page for 30 days.
- press gets about half of the web standards tests right that it was given, so some pages look different in it. F8 moves
  a site to the full engine. See [COMPLIANCE.md](COMPLIANCE.md).
- Pane blocks advertisements and Edge does not. That is part of the difference, above all on BBC News.

Measured on 30 December 2026, YouTube on 31 December, with `tests/bench.ps1`, middle of three runs, on a laptop with a Core Ultra 5 226V, 16 GB
and Windows 11, with live pages. Edge was version 159, with a new profile and signed out, and was measured right after
Pane. The laptop was on battery when Pane's turn began and on its charger for Edge's, which can only have helped Edge. YouTube was
measured on battery for all three. Memory is the private working set 8 seconds after the page shows, or 12 seconds after the last tab was opened.

## Build

On Linux and Mac, with Rust:

    cargo build --release --manifest-path desktop/Cargo.toml

`desktop/ci/linux.sh` names the packages that Linux needs, and `desktop/ci/mac.sh` makes the app for a Mac.

On Windows, with Rust and the C++ build tools of Visual Studio:

    cargo build --release

The program is then `target\release\pane-browser.exe`. Servo is built apart: see [servo/README.md](servo/README.md).

    pane-browser [--private] [--data FOLDER] [ADDRESS]

## AI agents

Pane speaks the Model Context Protocol. There is no network port: an agent starts `pane-browser --mcp`, which
talks to the browser through a pipe that only your Windows user can open. It is off until you switch it on
(More menu, AI agents). The menu also copies the command that connects Claude Code.

**In your own browser.** You are asked for every site, and for every tab that the agent did not open itself. One
agent at a time can use a tab. You are asked again before a form is sent, or before something is bought, deleted or
agreed to, and before a page sends anything because of what an agent did. Agents cannot fill in passwords or card details, choose files, download, open windows or fill the screen.

**In a disposable browser**, with `pane-browser --mcp --disposable`. It has none of your accounts, reaches only the
public web, and is erased when the agent ends. Add `--read-only` for an agent that may only look, or
`--allow localhost:3000` for one address on your own computer. The agent can ask to hand an address over to your
own browser. You decide, and it gets no access there. A page in your browser that hides orders for agents is moved into a
disposable one, where the agent can only read.

What agents did is in `agent-record.jsonl` in Pane's data folder. Every line carries a mark made from the line before,
and `pane-browser --check-record FILE` tells whether a line was changed.

## Tests

    cargo test
    cargo test --manifest-path press\Cargo.toml
    powershell -ExecutionPolicy Bypass -File tests\agent.ps1 -exe target\release\pane-browser.exe
    powershell -ExecutionPolicy Bypass -File tests\access.ps1 -exe target\release\pane-browser.exe
    powershell -ExecutionPolicy Bypass -File tests\tabs.ps1 -exe target\release\pane-browser.exe
    cargo run --release --manifest-path press\Cargo.toml --example fuzz 1 60
    powershell -ExecutionPolicy Bypass -File tests\guided.ps1
    cargo run --release --manifest-path press\Cargo.toml --example wpt CHECKOUT 0 1 css/CSS2
    powershell -ExecutionPolicy Bypass -File tests\bench.ps1 -exe target\release\pane-browser.exe

The third, fourth and fifth open windows and use them by themselves. So does the last one, which
measures memory and time next to Edge: leave the computer alone while it runs. The one before it needs a checkout of the
[Web Platform Tests](https://github.com/web-platform-tests/wpt).

On Linux and Mac:

    cargo test --manifest-path press/Cargo.toml
    cargo test --manifest-path desktop/Cargo.toml

`desktop/ci/linux.sh` and `desktop/ci/mac.sh` do these, build the packages and then work the real window. They are made for
GitHub's computers: the one for Linux installs packages, and Pane itself, with `sudo`.

## Parts

| Folder | |
| --- | --- |
| `src` | The browser: window, tabs, filters, passwords, agents |
| `desktop` | The windows for Linux and Mac. They share tabs, filters and more with `src` |
| `press` | The reading engine. [How it works](press/README.md) |
| `servo` | Servo as an engine for single sites |
| `tests` | Agent mode and screen readers, tested against the real browser |

## Credits

Pane is made by [ipratikmenon](https://github.com/ipratikmenon), whose idea and decisions it is, together with
[Claude](https://claude.com/claude-code), Anthropic's AI model, which wrote the code and the tests.

## Licence

[MIT](LICENSE). You may use, change and share Pane, also in closed products, as long as you keep the licence text.
The libraries it is built with have licences of their own. One of them, `adblock`, is under MPL 2.0: who changes its
files and shares the result has to share those files too.
