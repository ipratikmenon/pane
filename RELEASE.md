Pane for Windows, and the first **previews for Linux and Mac**.

| System | File |
| --- | --- |
| Windows 10 and 11, 64-bit | `pane-windows-x86_64.zip`: unpack it and start `pane-browser.exe` |
| Mac, macOS 14 or later, Apple and Intel chips | `pane-mac.dmg`, or `pane-mac.zip` |
| Debian 13, Ubuntu 24.04 or later, 64-bit Intel and AMD | the `.deb`: `sudo apt install ./pane_*.deb` |
| Other Linux with GTK 4.12 and WebKitGTK 6.0 | `pane-linux-x86_64.tar.gz`, see `README.txt` in it |

**None of these files is signed**, because the certificates have to be bought. Windows and macOS will warn you. They were
built by GitHub from the source of this tag, and `SHA256SUMS` lets you check that yours are the same. On a Mac, try
to open Pane once, then allow it in System Settings, Privacy & Security, "Open Anyway". If you would rather not, build Pane
yourself.

New: the tab menu (Ctrl+Shift+A, on a Mac Shift+Cmd+A) with a search through open and closed tabs, "Organize tabs", and
workspaces.

The previews have no AI agent mode, password store, extensions, reader view or side panel. They were tested by programs on GitHub's
computers, not yet by people. See COMPLIANCE.md in the source.
