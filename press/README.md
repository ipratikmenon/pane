# press

A third page engine for Pane, for pages one reads: articles, docs, news, search results, forums.
It holds such a page in 10 to 23 MB, all in one process. Everything else it hands to the full
engine, with a reason. Pane tries it first for every page; see "In Pane" below. This crate also makes a
small program of its own for trying things out:

    press [--shot out.png] [--stats] ADDRESS

Other switches: `--tour` (scrolls to the end, times each frame, leaves), `--size WxH`, `--scale N`,
`--at Y`, `--tall N`, `--dark`, `--tape` (prints the list), `--force` (shows what would be handed
over). `--shot` ends with 0 for shown, 3 for handed over, 1 for failed.

## The idea

A browser keeps a page alive: document, styles, boxes, layers, a script engine, a GPU process. A page
one only reads does not need to live. So it is treated like source code: compiled once, printed often.

1. **Link.** The HTML is read first, and its tag, class and id names are the symbol table. A CSS
   selector that names anything the page does not have is dropped while the sheet is being read, and a
   rule's declarations are only parsed when it first matches.
2. **Compile.** Cascade and layout run once and write straight to the *tape*: a flat list of text,
   boxes and pictures. There is no box tree. Then document and styles are freed.
3. **Print.** The processor draws the tape into a plain bitmap, without Direct2D or Direct3D. Letters
   come from DirectWrite through a small cache. Scrolling moves the rows already there and prints the
   strip that appeared.
4. **Pictures** are decoded at the size shown, only near the view, and dropped after.

The page's source stays, packed. Resizing, zooming, dark mode, opening a `<details>` and going back
all compile it again. A sleeping tab keeps only that source.

## The way to the full engine

`judge.rs` decides, and `View` reports `HandOver { url, why }`. It asks twice:

- from the source, as soon as there is a first part to show: passwords, video pages, empty application
  shells, "enable JavaScript", refusals, forms, players, canvas, scripts that join letters;
- from the finished tape: text on text, text cut off, columns one letter wide, text the colour of its
  background, headings or most of the text still hidden.

Clicking a form field, a player or a script button hands over too. A page wrongly shown is worse than
one handed over, so doubt means hand over.

## In Pane

Pane starts itself again as `pane-browser.exe --press` (`src/reading.rs`) and talks to it in lines of JSON
(`src/apart.rs`). That process runs at low integrity, may not start others, may use 1 GB at most, and ends
with Pane. It can still read the user's files, which low integrity does not prevent. If it crashes, the
page on screen goes to WebView2.

These go straight to WebView2 (`App::choose` in `src/app.rs`): sites where the user signs in or has a saved
password, addresses that look like part of a sign-in or that may work only once, whatever AI agents open,
everything while a screen reader runs, well-known applications such as YouTube (`shields::is_app`), and
pages handed over in the last 30 days. After two such pages in one session, video pages aside, the whole
site goes there for a week. This is kept in `unfit.json`, never for a private window, and "Delete all
cookies and data" empties it. F8 moves a site by hand and is remembered. The More menu switches the reading engine off.

A page that is handed over is fetched twice. Someone already signed in to a site before Pane knew of it
sees it signed out until they press F8.

## On Linux and Mac

The same engine, with other parts for what Windows brings along: fontconfig and `skrifa`, or CoreText, for letters, `rustls` with the
system's certificates for the network, and Rust decoders for pictures. `press --shot` works there; its own small window is only on
Windows. Pane for Linux and Mac runs press inside the browser, not in a process of its own.

There it speaks HTTP/1.1 only, knows proxies from environment variables and a Mac's settings but no PAC files, and ignores the
rotation and colour profile of photos.

## The parts

| File | Does |
|---|---|
| `html.rs` | source to nodes that point into it |
| `css.rs`, `style.rs`, `cascade.rs` | selectors and linking, values, which rule wins |
| `layout.rs`, `layout/boxes.rs` | blocks, lines, floats, positioned; flex, grid, tables |
| `tape.rs` | the list, bands for fast lookup, links, find |
| `text.rs`, `image.rs`, `paint.rs` | DirectWrite, WIC and SVG, the printer |
| `judge.rs` | yes, or no with a reason |
| `compile.rs` | the steps above in order |
| `net.rs`, `url.rs` | WinHTTP: no cookies, no cache, referrer is the origin only |
| `view.rs` | one tab: loading, history, scroll, links, find, select, sleep. Knows no window |
| `main.rs`, `mem.rs` | the window and command line, memory figures |

`Options::block` takes an ad filter such as Pane's `Shields`, and `Options::hide` a function that names the
parts to hide. Alone it has neither.

## Limits

- No scripts, web fonts (text falls back, icon fonts are left out), kerning, animation, shadows,
  columns, subgrid, container queries, masks with gradients, and few transforms.
- `sticky` stands still; fixed parts other than top bars are left out; boxes that scroll inside a page
  do not scroll.
- Arabic, Hebrew, Indic and similar scripts are handed over. So are drawings with words in them;
  SVG picture files with words (badges) show without them.
- No typing in forms, no sign-in, no cookies: whoever is signed in needs the full engine.
- No brotli and no HTTP cache, so a page is fetched again on each visit.
- Without an ad filter, the empty places of ads stay.
- No accessibility tree: a screen reader sees nothing.

## Measurements

27 December 2026, release build, window 1280 x 900, three runs each, other work on the PC. Memory is the
private working set; `press` has no child processes. Its exe is 3.2 MB.

| Page | after load, MB | after scrolling to the end, MB | WebView2 in Pane, MB |
|---|---|---|---|
| Wikipedia, Rust | 14.6 - 14.9 | 16.6 - 16.8 | 181 - 183 |
| Wikipedia, World War II | 17.5 - 18.0 | 21.8 - 22.5 | not measured |
| BBC News | 16.0 - 16.8 | 15.4 - 15.9 | 200 - 212 |
| GitHub README | 12.3 - 12.6 | 12.0 - 12.2 | 199 - 201 |
| Python docs | 10.3 - 10.8 | 11.1 - 11.5 | not measured |
| Hacker News | 10.0 - 10.1 | 10.1 - 10.3 | 103 - 104 |

WebView2: two runs each, 20 s after start, all 7 processes. That includes Pane's own window, tabs and ad
filter, which `press` alone does not have.

| Page | first byte to first print, ms | start to first print, ms | style sheets in to full tape, ms | frame: median / 95% / worst, ms |
|---|---|---|---|---|
| Wikipedia, Rust | 330 - 407 | 920 - 978 | 68 - 111 | 3.1 / 5.5 / 30 |
| Wikipedia, World War II | 376 - 576 | 1040 - 1318 | 114 - 124 | 2.6 / 4.7 / 14 |
| BBC News | 43 - 66 | 228 - 1398 | 0 - 19 | 2.8 / 6.8 / 11 |
| GitHub README | 211 - 217 | 721 - 2382 | 58 - 74 | 2.8 / 5.1 / 6 |
| Python docs | 86 - 123 | 230 - 559 | 11 - 39 | 2.8 / 4.7 / 15 |
| Hacker News | 285 - 333 | 1221 - 1353 | 5 - 6 | 3.5 / 4.6 / 15 |

The first two columns are mostly the network. On a quieter PC, earlier builds needed 28 ms for the tape
of the Rust article and 1.1 - 1.7 ms for a middle frame. Speed was not compared with WebView2: there is
no fair way to time its first paint from outside.

**Right decisions.** On the 80 pages it was tuned on: 42 shown, 36 handed over, 2 unreachable;
no shown page was broken in its first screen, about a third had visible flaws. On 40 pages it had never seen, at first try: 26 shown, 13 handed over, 1
unreachable. Of those 26, 5 should have been handed over (Tailwind docs, TikTok, DW, Trello, lichess).
Three of these are fixed since; Trello and lichess are still shown.
