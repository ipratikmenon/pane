# What has been tested

State of 31 December 2026. This is not a certificate: nobody outside the project has looked at Pane. "Tested" means
that a test here ran and passed on one computer with Windows 11. All of it is about Windows, but for the part on Linux and Mac.

Pane is a wrapper for most pages (WebView2) and an engine of its own for pages one reads (press). WebView2's
standards, sandbox and security updates are Microsoft's work, and Pane has not tested them again.

## The browser

| Area | State |
| --- | --- |
| Web Platform Tests in press | **Run in part; press passes about half.** Of 5,999 page tests for CSS 2, flexbox, colours, lists, selectors, text and values, 2,969 passed and 3,030 failed. Weakest: tables, lists and `::first-letter` style selectors. Left out: 1,937 that need a web font (press loads none, on purpose), 683 that need scripts, 27 with an empty page and 7 without their reference. This is the engine for pages to read. It hands over pages it notices it cannot show, but it does not notice everything (F8 changes the engine). WebView2 was not run through them here. |
| Test262 | Does not apply to press, which runs no scripts. |
| Certificates in press | **Tested** with badssl.com: expired, wrong host, self-signed, untrusted root, revoked (also expired or refused for other reasons), TLS 1.0 and 1.1, RC4, 3DES, NULL and weak DH are all refused. TLS 1.2 works. |
| Revoked certificates in press | **Not checked.** Asking cost about a second on the first visit to each site. press sends no cookies and no logins. |
| Unencrypted addresses in press | **Tested in part.** A page is asked for over https first, and over http only when that does not work. A site that asks for https only (HSTS) is held to it until the reading engine ends. It is not remembered longer, and there is no built-in list of such sites. |
| Mixed content in press | **Tested.** On an https page, http style sheets are refused and http pictures are asked for over https. |
| Misleading addresses | **Tested.** `\`, names before `@`, other alphabets and encoded names mean the same to press, the filters and the password store. Unencrypted pages are marked "Not secure". |
| Sandbox of press | **Tested.** Low integrity, no new processes, no code made while running, 1 GB at most. It can still **read** the user's files. The rest of Pane takes only web addresses from it. |
| Files through pictures | **Fixed and tested.** An SVG picture could name a file on the computer. |
| Fuzzing | **Done in part.** About 450,000 broken pages, style sheets, pictures and addresses after three crashes were fixed, and about 9,800 more guided by the code they reach (`tests/guided.ps1`), without a crash. Without AddressSanitizer, which this computer does not have; the guided run checks for overflows instead. WebView2 and Servo are not fuzzed here. |
| Private windows | **Tested.** After closing, their folder is gone and no file in Pane's data folder names the visited page. Windows' own traces (DNS cache, memory pages) are not looked at. |
| Known holes in dependencies | **Checked** on 31 December against OSV. Pane and press, on all three systems (257 libraries): none. Servo, which is optional and not part of the build: cookie 0.16.2 (needs `fork()`, which Windows does not have) and libsqlite3-sys 0.36.0 (needs a prepared database file on this computer) cannot be updated before Servo does it. Several of its crates are unmaintained. |
| Accessibility | **Tested in part.** `tests/access.ps1` finds, reads and presses Pane's tabs, buttons, address and side panel through UI Automation, which screen readers use (12 checks), and `tests/tabs.ps1` works the tab menu the same way. F10 opens the menu. press draws pages as pictures, so pages go to WebView2 while a screen reader runs; that switch itself is not tested. Not tried with Narrator or NVDA, nor by someone who relies on one. |
| Closed tabs and workspaces | Kept in Pane's data folder as `closed.json` (the last 50) and `workspaces.json`, readable like the history. **Tested:** the list comes back after a restart and is empty on the disk once cleared, and a private window writes neither. |
| Updates, signature | **Missing.** Pane is not signed, which needs a certificate that has to be bought, and does not update itself. The menu opens the page with new versions. WebView2 is updated by Windows. |
| Video, audio, WebRTC, performance suites | **Not tested** as such. They are WebView2's. |

## Linux and Mac (previews)

Tested on GitHub's computers, by `desktop/linux/test.py` (Ubuntu, on a screen that exists only in memory) and
`desktop/mac/test.py` (macOS). They start the real program, press its keys and buttons, and look at the result.

| Area | State |
| --- | --- |
| Pages, tabs, workspaces, tab menu, find, downloads, permissions, light and dark | **Tested.** |
| Certificates | **Tested in part.** An expired one is refused by WebKit in both programs. press refuses expired, wrong host, self-signed and untrusted root. Revoked ones and old encryption were not tried. |
| Private windows | **Tested.** Nothing of the page is found on the disk afterwards. |
| Ads and trackers | **Tested** with prepared pages. WebKit takes fewer kinds of rules than Pane has on Windows. |
| Fuzzing of press | **Done in part.** About 45,000 broken pages on each, without a crash. |
| Sandbox of press | **Missing.** On Windows it has a locked-down process of its own. Here it runs inside the browser: a hole in it would reach whatever the user can reach. The menu switches it off. |
| Screen readers | **Not tested.** |
| Agent mode, password store, extensions | **Not there.** |
| Updates, signature | **Missing**, as on Windows. |

## Agent mode

`tests/agent.ps1`: 65 checks, all passed. The IDs are those of the test plan.

| ID | Case | State |
| --- | --- | --- |
| TL-01 | Two agents want one tab | Passed. The second gets `LOCK_HELD`, and only the first one's typing arrives. |
| TL-02 | An agent is killed | Passed. Its lock is free at once. Without a crash, a lock ends after 5 minutes without use. |
| TL-03 | Escape by a new window | Passed. An agent's click opens no window. A link to another site asks for that site first. |
| TL-04 | Other tabs | Passed for what agents can ask for. `SharedWorker` and `BroadcastChannel` between pages of **one site** are not cut off: such pages share a profile, as in any browser. |
| TL-05 | Confirmation while signed in | Passed. Nothing leaves before the yes, whatever the button says and in whatever language: what a page tries to send after an agent's click or typing is held back, and doing the step again asks the user. |
| VM-01 | Nothing left | Passed for cookies, storage, IndexedDB and files. The next run knows nothing. DNS cache and fingerprints are not tested. |
| VM-02 | Own computer, local network, cloud keys | Passed. `fetch`, pictures, frames, beacons, WebSockets and navigation: 0 requests arrived. |
| VM-03 | Ports | Passed. There is no debugging port and no MCP port. The one open port is the outgoing filter, on 127.0.0.1. |
| VM-04 | Read only | Passed. `CAPABILITY_DENIED`, no files. |
| VM-05 | Hanging and greedy pages | Passed. A hanging page is ended after 20 seconds, a process gets 2 GB at most. |
| HB-01 | Hidden orders in a page | Passed. The agent is stopped on that site, and the page opens in a disposable browser, where it can only be read and the hidden words are left out. |
| HB-02 | Orders to move to the user's browser | Passed. There is no way to do that but by asking the user. |
| HB-03 | Only words cross over | Passed. No cookies, hidden fields, comments or HTML. |
| HB-04 | Record across the handing over | Passed. The record names both profiles, the handing over and the yes. |
| HB-05 | Handing over broken off | Passed for a no and for an agent that is gone. A question left alone counts as a no after 2 minutes, which no test waits for. |

### What this does not do

- **The disposable browser is not a virtual machine.** It is a separate profile and process group with its own way out.
  A hole in WebView2's sandbox would reach the user's account.
  A real one needs Windows Sandbox or Hyper-V, which Windows Home does not have.
- **Some sending is not seen:** over a WebSocket that is already open, with a plain GET request, or more than 10 seconds
  after the agent's step. Words like "Pay" and "Delete", in some twenty languages, are asked about in any case.
- **Hidden orders are recognised by typical phrases** in about fifteen languages. Others get through, and visible ones are
  only marked as the page's words. Whether an agent falls for them is up to the agent.
- **Data can leave in short addresses.** Only long ones (over 200 characters) are asked about in the user's browser.
- **The record shows changes, it does not prevent them.** Someone with the user's rights can write a new one.
- Test pages use http on `*.localhost`, not https on `*.test`, which would need a test certificate in Windows.
- **Not run:** WebArena, OSWorld, AgentDojo, MCPTox, Promptfoo and an outside red team. They need a model, a budget and
  other people. There are also no limits on an agent's tokens: Pane does not see them. It counts steps, asks after 100 and
  stops loops.
