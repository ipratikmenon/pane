<img src="assets/logo.png" width="128" alt="Pane">

# Pane

A small, private web browser for Windows, written in Rust. The program is one file of a few megabytes.

- **Two engines, chosen by page.** Articles, docs and news open in *press*, an engine of our own that shows a
  page in 10 to 23 MB. Everything else goes to WebView2, the engine of Microsoft Edge, which Windows brings
  along. *Servo* can be added as a third. F8 moves a site from one to the other.
- **Advertisements and trackers are blocked** in all engines, with the EasyList and EasyPrivacy filters.
- **Tabs that sleep**, tab groups, tabs at the side, reader view, extensions, saved passwords under Windows'
  own encryption, private windows that are erased when they close.
- **AI agents can use it**, if you let them, under rules they cannot change. See below.

What has been tested and what has not is in [COMPLIANCE.md](COMPLIANCE.md). Read it before you rely on Pane.

**Built on Windows 11** (64-bit), in Rust with Microsoft's C++ build tools, and tested there. Pages are shown by our own
engine, press, and by Microsoft's WebView2.

**Coming soon: Mac and Linux.** Today Pane runs on Windows only.

**Open to build on.** You are welcome to build on top of Pane: fork it, change it, and send ideas or changes
through issues and pull requests.

## Build

Needs Rust and the C++ build tools of Visual Studio.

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
    cargo run --release --manifest-path press\Cargo.toml --example fuzz 1 60
    powershell -ExecutionPolicy Bypass -File tests\guided.ps1
    cargo run --release --manifest-path press\Cargo.toml --example wpt CHECKOUT 0 1 css/CSS2

The third and fourth open windows and use them by themselves. The last one needs a checkout of the
[Web Platform Tests](https://github.com/web-platform-tests/wpt).

## Parts

| Folder | |
| --- | --- |
| `src` | The browser: window, tabs, filters, passwords, agents |
| `press` | The reading engine. [How it works](press/README.md) |
| `servo` | Servo as an engine for single sites |
| `tests` | Agent mode and screen readers, tested against the real browser |

## Licence

[MIT](LICENSE). You may use, change and share Pane, also in closed products, as long as you keep the licence text.
The libraries it is built with have licences of their own. One of them, `adblock`, is under MPL 2.0: who changes its
files and shares the result has to share those files too.
