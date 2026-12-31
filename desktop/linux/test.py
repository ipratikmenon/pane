"""Drives the real program on a screen of its own: python3 test.py PROGRAM. Needs Xvfb, openbox, xdotool."""
import http.server, json, os, re, signal, stat, subprocess, sys, tempfile, threading, time, traceback
from pathlib import Path

PROGRAM, OUT = sys.argv[1], Path(os.environ["OUT"])
home = Path(tempfile.mkdtemp(prefix="home"))
runtime = Path(tempfile.mkdtemp(prefix="run"))
os.chmod(runtime, 0o700)
ENV = {k: v for k, v in os.environ.items() if not k.startswith("XDG_")}
ENV.update(HOME=str(home), XDG_RUNTIME_DIR=str(runtime), LANG="C.UTF-8")
DATA = home / ".local/share/pane"
CANARY = "canary7f3a91"
bad = 0


def check(name, ok, more=""):
    global bad
    bad += not ok
    print(f"{'ok ' if ok else 'BAD'} {name}{f'  ({more})' if more != '' else ''}", flush=True)
    return ok


# ---- A small web of our own ----

ARTICLE = """<!doctype html><html lang=en><head><title>A quiet article</title><meta name=description content=x>
<style>body{max-width:42em;margin:2em auto;padding:0 1em;font:17px/1.6 serif}h1{font-size:2em}a{color:#0645ad}</style></head><body><article>
<h1>A quiet article</h1><p>Words to read, with a <a href="/second">link to a second page</a> in them.</p>""" + "".join(
    f"<h2>Part {i}</h2><p>{'The harbour was still, and the boats lay in two rows along the wall. ' * 9}</p>" for i in range(1, 9)) + "</article></body></html>"
PAGES = {
    "/article": ARTICLE,
    "/second": ARTICLE.replace("A quiet article", "The second page"),
    "/app": "<!doctype html><title>Empty</title><div id=root></div><script>setTimeout(()=>{document.title='Made by script';document.getElementById('root').innerHTML='<h1>Made by script</h1><button>Press</button>'},200)</script>",
    "/title": "<!doctype html><title>Before</title><canvas id=c></canvas><script>let n=0;const t=setInterval(()=>{document.title='Title from a script '+(++n);if(n==3)clearInterval(t)},200)</script>",
    "/ads": """<!doctype html><title>ads</title><div id=root></div><div class=ADCLASS style="height:90px;width:300px">AD</div><script>
      const r={gpc:navigator.globalPrivacyControl===true};let s=document.createElement('script');s.onload=()=>r.net='open';s.onerror=()=>r.net='blocked';s.src='https://securepubads.g.doubleclick.net/tag/js/gpt.js';document.head.append(s);
      setTimeout(()=>{r.slot=document.querySelector('.ADCLASS').offsetHeight?'shown':'hidden';document.title='ads '+r.net+' '+r.slot+' gpc '+r.gpc},5000)</script>""",
    "/opener": "<!doctype html><title>Opener</title><style>button{position:fixed;inset:0;width:100%;height:100%}</style><button onclick=\"window.open('/popup','w','width=300,height=300')\">open</button><script>addEventListener('message',e=>document.title='Answered '+e.data)</script>",
    "/popup": "<!doctype html><title>Popup</title><script>setTimeout(()=>{opener.postMessage('yes','*');window.close()},1500)</script>",
    "/keep": f"<!doctype html><title>Keep</title><canvas></canvas><script>document.cookie='c={CANARY}; max-age=99999';localStorage.setItem('k','{CANARY}');indexedDB.open('{CANARY}');setTimeout(()=>document.title='Kept {CANARY}',800)</script>",
    "/mail": "<!doctype html><title>Mail</title><canvas width=1 height=1></canvas><style>a{position:fixed;inset:0;background:#8fb8de}</style><a href='mailto:somebody@example.com'>all of it</a>",
    "/where": "<!doctype html><title>Where</title><canvas></canvas><script>navigator.geolocation.getCurrentPosition(()=>document.title='found',e=>document.title='no '+e.code)</script>",
    "/links": "<!doctype html><title>Links</title><canvas width=1 height=1></canvas><script>document.title='Links ready'</script><style>a{position:fixed;inset:0;background:#8fb8de}</style><a href='/title?utm_source=x&id=1'>all of it</a>",
}
asked, started = [], []


class Web(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        path = self.path.split("?")[0]
        asked.append(self.path)
        if path == "/file":
            body = b"the file"
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Content-Disposition", 'attachment; filename="..%s..%s.evil name.txt"' % ("/", "/"))
        else:
            page = PAGES.get(path)
            body = (page or "nothing here").encode()
            self.send_response(200 if page else 404)
            self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *a):
        pass


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Web)
threading.Thread(target=server.serve_forever, daemon=True).start()
SITE = f"http://127.0.0.1:{server.server_port}"

# ---- The program ----


def sh(*a, ok=True):
    r = subprocess.run(a, capture_output=True, text=True, errors="replace", env=ENV)
    if ok and r.returncode:
        print("  ", *a, r.stderr.strip(), flush=True)
    return r.stdout.strip()


def start(*args, **env):
    log = open(OUT / "program.txt", "a")
    print("  start", *args, flush=True)
    started.append(subprocess.Popen([PROGRAM, *args], env={**ENV, **env}, stdout=log, stderr=log))
    return started[-1]


def titles():
    return [(w, sh("xdotool", "getwindowname", w, ok=False)) for w in sh("xdotool", "search", "--onlyvisible", "--name", " - Pane$", ok=False).split()]


def wait(want, secs=30, step=0.25):
    """Waits for something to be true, or for a title that matches."""
    end = time.time() + secs
    while time.time() < end:
        r = want() if callable(want) else next((t for t in titles() if re.search(want, t[1])), None)
        if r:
            return r
        time.sleep(step)
    return None


def title(name, want, secs=30):
    r = wait(want, secs)
    if not r:
        shot("bad-" + re.sub(r"\W+", "-", name)[:40])
    return check(name, bool(r), "" if r else titles())


def key(*k, pause=0.35):
    for x in k:
        # By name, xdotool presses Alt as well for these.
        sh("xdotool", "key", "--clearmodifiers", {"F5": "71", "F10": "76"}.get(x, x))
        time.sleep(pause)


def text(t, pause=0.4):
    sh("xdotool", "type", "--delay", "25", t)
    time.sleep(pause)


def go(url):
    key("ctrl+l")
    text(url)
    key("Return")


def click(x, y, button=1):
    sh("xdotool", "mousemove", "--window", titles()[0][0], str(x), str(y))
    time.sleep(0.2)
    sh("xdotool", "click", str(button))
    time.sleep(0.3)


def shot(name):
    time.sleep(0.7)
    sh("import", "-window", "root", str(OUT / f"{name}.png"))


def tree(pid):
    """The program and all below it."""
    kids = {}
    for p in Path("/proc").iterdir():
        if p.name.isdigit():
            try:
                kids.setdefault(int((p / "stat").read_text().rsplit(")", 1)[1].split()[1]), []).append(int(p.name))
            except OSError:
                pass
    out, todo = [], [pid]
    while todo:
        p = todo.pop()
        out.append(p)
        todo += kids.get(p, [])
    return out


def name_of(p):
    # A page's process runs in a sandbox: only root may ask what it is.
    return Path(sh("sudo", "readlink", f"/proc/{p}/exe", ok=False)).name


def webkit(p, kind="WebKitWebProcess"):
    return [x for x in tree(p.pid) if name_of(x) == kind]


def memory(p, name):
    total, parts = 0, []
    for x in tree(p.pid):
        r = subprocess.run(["sudo", "cat", f"/proc/{x}/smaps_rollup"], capture_output=True, text=True).stdout
        kb = sum(int(m) for m in re.findall(r"Private_(?:Clean|Dirty):\s+(\d+) kB", r))
        total += kb
        if kb > 500:
            parts.append(f"{name_of(x) or '?'} {kb / 1024:.0f}")
    print(f"MEMORY {name}: {total / 1024:.0f} MB private  ({', '.join(parts)})", flush=True)


def end(p, how=None):
    if how:
        p.send_signal(how)
    elif w := titles():
        sh("xdotool", "windowactivate", w[0][0])
        key("alt+F4")
    try:
        return p.wait(15)
    except subprocess.TimeoutExpired:
        check("the program ends", False)
        p.kill()
        return p.wait()


def files(d):
    return {str(p.relative_to(d)): (p.stat().st_size, p.stat().st_mtime_ns) for p in sorted(d.rglob("*")) if p.is_file()}


def saved(name):
    return json.loads((DATA / f"{name}.json").read_text())


def usual():
    print("== a page to read", flush=True)
    p = start(SITE + "/article")
    title("an article opens", r"^A quiet article - Pane$")
    time.sleep(1)
    check("it is shown without WebKit", not webkit(p) and not webkit(p, "WebKitNetworkProcess"))
    shot("light-article")

    key("Page_Down", "Page_Down")
    shot("light-article-down")
    key("ctrl+f")
    text("harbour")
    shot("light-find")
    key("Escape")
    check("the data folder is private", stat.S_IMODE(DATA.stat().st_mode) == 0o700, oct(DATA.stat().st_mode))

    print("== WebKit, a second start", flush=True)
    q = start(SITE + "/app")
    title("a page made by a script is handed over", r"^Made by script - Pane$", 60)
    check("the second start handed its address over and ended", q.wait(15) == 0 and len(titles()) == 1)
    check("WebKit shows it", len(webkit(p)) == 1, len(webkit(p)))
    shot("light-webkit")
    key("ctrl+t")
    title("a new tab", r"^New tab - Pane$")
    shot("light-new-tab")
    go(SITE + "/title")
    title("a title set by a script", r"^Title from a script 3 - Pane$")

    print("== tab menu", flush=True)
    key("ctrl+shift+a")
    shot("light-tab-menu")
    text("quiet")
    shot("light-tab-menu-search")
    key("Return")
    title("Enter goes to the tab that was searched", r"^A quiet article - Pane$")
    key("ctrl+shift+a", "Down", "Return")
    shot("light-tab-menu-open-tabs")
    key("Escape", "ctrl+3")
    title("Ctrl+3 goes to the third tab, from any page", r"^Title from a script 3 - Pane$")
    key("ctrl+w")
    title("Ctrl+W closes it, with the keyboard in a page of WebKit", r"^(Made by script|A quiet article) - Pane$")
    key("ctrl+shift+a")
    shot("light-tab-menu-closed")
    text("from a script")
    key("Return")
    title("it comes back from Recently Closed", r"^Title from a script 3 - Pane$")

    print("== vertical tabs, workspaces", flush=True)
    key("ctrl+shift+e")
    shot("light-vertical")
    key("ctrl+shift+a")
    shot("light-vertical-tab-menu")
    key("Escape", "ctrl+shift+e")
    # Up from "Open Tabs" is the last command above the field.
    key("ctrl+shift+a", "Down", "Up", "Return")
    shot("light-workspaces")
    key("Up", "Up", "Return")
    time.sleep(1)
    shot("light-name")
    text("Work")
    key("Return")
    title("a new workspace is empty", r"^New tab - Pane$")
    go(SITE + "/second")
    title("a page in it", r"^The second page - Pane$")
    key("ctrl+shift+a", "Down", "Up", "Return")
    shot("light-workspaces-two")
    key("Down", "Down", "Down", "Return")
    title("back in the first workspace", r"^Title from a script 3 - Pane$")
    key("ctrl+1")
    title("all its tabs are there", r"^A quiet article - Pane$")

    print("== menus", flush=True)
    key("F10")
    shot("light-menu")
    key("Escape")
    click(1145, 65)
    shot("light-menu-clicked")
    key("Escape")
    click(400, 500, 3)
    shot("light-page-menu")
    key("Escape")
    click(200, 25, 3)
    shot("light-tab-context")
    key("Escape")

    print("== what pages may do", flush=True)
    key("ctrl+t")
    go(SITE + "/opener")
    title("a page that opens a window", r"^Opener - Pane$")
    click(500, 400)
    title("the window that it opens is a tab", r"^Popup - Pane$")
    title("they can talk, and it closes itself", r"^Answered yes - Pane$")
    go(SITE + "/links")
    title("a page with a link", r"^Links ready - Pane$")
    click(500, 400, 2)
    time.sleep(2)
    title("the middle button opens behind", r"^Links ready - Pane$")
    click(500, 400)
    title("a click follows the link", r"^Title from a script 3 - Pane$")
    check("tracking is taken off addresses", "/title?id=1" in asked and "/title?utm_source=x&id=1" not in asked, [a for a in asked if a.startswith("/title?")])
    go(SITE + "/file")
    f = home / "Downloads/evil_name.txt"
    check("a download gets a harmless name", bool(wait(lambda: f.exists() and f.read_text() == "the file", 20)), sorted(str(x) for x in home.glob("**/*evil*")))
    shot("light-download")
    go(SITE + "/where")
    time.sleep(3)
    shot("light-permission")
    key("Escape")
    title("a question that is closed means no", r"^no 1 - Pane$")
    go(SITE + "/mail")
    title("a page with a link to write a letter", r"^Mail - Pane$")
    click(500, 400)
    time.sleep(1.5)
    shot("light-outside")
    key("Escape")
    title("which stays when nothing is opened", r"^Mail - Pane$")

    print("== a page that crashes", flush=True)
    for x in webkit(p):
        subprocess.run(["sudo", "kill", "-KILL", str(x)])
    title("a crash is told in the title", r"^Crashed: press Reload - Pane$")
    key("F5", pause=1)
    title("Reload brings the page back", r"^Mail - Pane$")
    shot("light-after-crash")
    key("Escape")
    check("the browser is still the same", p.poll() is None)

    print("== the filter", flush=True)
    made = DATA / "filters/webkit.txt"
    check("rules for WebKit are made from the lists", bool(wait(made.exists, 420, 2)), made.read_text() if made.exists() else sorted(files(DATA / "filters")))
    # A class name that the list itself hides everywhere.
    lists = tempfile.mkdtemp(prefix="lists")
    sh(PROGRAM, "--update-filters", lists)
    easy = Path(lists, "list0.txt").read_text()
    PAGES["/ads"] = PAGES["/ads"].replace("ADCLASS", re.search(r"^##\.([A-Za-z][\w-]+)$", easy, re.M)[1])
    time.sleep(3)
    go(SITE.replace("127.0.0.1", "news.example") + "/ads")
    title("ads are blocked and their places hidden", r"^ads blocked hidden gpc true - Pane$", 40)

    print("== the end, and again", flush=True)
    end(p, signal.SIGTERM)
    check("tabs are kept when the system ends it", len(saved("session")["tabs"]) >= 3, len(saved("session")["tabs"]))
    check("and the workspace", [w["name"] for w in saved("workspaces")] == ["Work"], [w["name"] for w in saved("workspaces")])
    check("a question that was closed is not kept as an answer", "location" not in json.dumps(saved("sites")))
    check("cookies have a file", (DATA / "web/cookies.sqlite").exists())
    p = start()
    title("the last tab comes back", r"^ads .* - Pane$", 40)
    shot("light-again")
    end(p)


def private():
    print("== private window", flush=True)
    before = files(DATA)
    p = start("--private", "--data", str(DATA), SITE + "/article?" + CANARY)
    title("an article in a private window", r"^A quiet article - Pane$")
    go(SITE + "/keep?" + CANARY)
    title("a page that stores things", f"^Kept {CANARY} - Pane$")
    shot("light-private")
    key("ctrl+t")
    go(SITE + "/second?" + CANARY)
    title("another tab", r"^The second page - Pane$")
    key("ctrl+w", "ctrl+shift+a")
    shot("light-private-tab-menu")
    key("Escape")
    end(p)
    time.sleep(1)
    after = files(DATA)
    check("the data folder is as it was", before == after, sorted(k for k in before.keys() | after.keys() if before.get(k) != after.get(k)))
    found = []
    for d in (home, runtime, "/tmp", "/var/tmp", "/dev/shm"):
        found += sh("sudo", "grep", "-rla", CANARY, str(d), ok=False).split("\n")
    found += [str(x) for d in (home, runtime) for x in d.rglob(f"*{CANARY}*")]
    check("nothing of it is on the disk", not any(found), [x for x in found if x])


def the_web():
    print("== real sites", flush=True)
    p = start("--data", str(DATA), "about:blank")
    time.sleep(3)
    memory(p, "an empty tab")
    end(p)
    p = start("https://en.wikipedia.org/wiki/Newspaper")
    title("Wikipedia opens", r"^Newspaper.* - Pane$", 60)
    time.sleep(4)
    # The site sometimes refuses its style sheets to addresses that many share. Then it may be WebKit.
    print("  Wikipedia is shown by", "WebKit" if webkit(p) else "the reading engine", flush=True)
    shot("light-wikipedia")
    memory(p, "Wikipedia, Newspaper")
    end(p)
    print("  handed over:", [(k, v.get("why")) for k, v in saved("unfit").items() if "wiki" in k] if (DATA / "unfit.json").exists() else sorted(files(DATA)), flush=True)
    p = start("https://en.wikipedia.org/wiki/Newspaper", GSK_RENDERER="cairo")
    title("the same without the graphics card", r"^Newspaper.* - Pane$", 60)
    time.sleep(4)
    memory(p, "Wikipedia, Newspaper, drawn without the graphics card")
    end(p)
    p = start("https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html")
    title("a chapter of a book opens", r"^What is Ownership.* - Pane$", 60)
    time.sleep(4)
    check("in the reading engine", not webkit(p))
    shot("light-book")
    memory(p, "chapter of the Rust book")
    end(p)
    p = start("https://www.youtube.com/")
    title("YouTube opens", r"YouTube.* - Pane$", 60)
    time.sleep(12)
    check("in WebKit", len(webkit(p)) >= 1)
    shot("light-youtube")
    memory(p, "YouTube")
    end(p)
    # More than once: what WebKit says of it is a matter of timing.
    for n in range(4):
        p = start("https://expired.badssl.com/")
        title("a site with an old certificate is not shown", r"^This page is not safe to open - Pane$", 60)
        time.sleep(1)
        check("nor its title", not wait(r"^expired", 2))
        shot("light-unsafe")
        end(p)


def dark():
    print("== dark, and tabs that rest", flush=True)
    p = start("--data", str(home / "dark"), SITE + "/article", GTK_THEME="Adwaita:dark", PANE_REST_AFTER="5")
    title("dark", r"^A quiet article - Pane$")
    shot("dark-article")
    key("ctrl+t")
    go(SITE + "/app")
    title("a page of WebKit in the dark", r"^Made by script - Pane$")
    key("ctrl+shift+a")
    shot("dark-tab-menu")
    key("Down", "Return")
    shot("dark-tab-menu-open-tabs")
    key("Escape")
    # The line above the workspaces puts tabs in order.
    key("ctrl+shift+a", "Down", "Up", "Up", "Return")
    time.sleep(1)
    shot("dark-groups")
    key("F10")
    shot("dark-menu")
    key("Escape", "ctrl+shift+e")
    shot("dark-vertical")
    key("ctrl+shift+e")
    n = asked.count("/app")
    key("ctrl+t")
    time.sleep(70)
    check("nothing is loaded without need", asked.count("/app") == n)
    key("ctrl+shift+Tab")
    title("a page that nobody looked at comes back", r"^Made by script - Pane$")
    check("and had been let go of", asked.count("/app") == n + 1, (n, asked.count("/app")))
    end(p)


wm = subprocess.Popen(["openbox", "--sm-disable"], env=ENV, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
glass = subprocess.Popen(["picom", "--backend", "xrender", "--config", "/dev/null"], env=ENV, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
time.sleep(1)
for part in (usual, private, the_web, dark):
    try:
        part()
    except Exception as e:
        traceback.print_exc()
        shot(f"bad-{part.__name__}")
        check(f"{part.__name__} went to its end", False, repr(e))
    # What one part leaves open must not disturb the next.
    for p in started:
        if p.poll() is None:
            p.kill()
            p.wait()
    time.sleep(1)
glass.terminate()
wm.terminate()
log = OUT / "program.txt"
if log.exists():
    lines = [re.sub(r"\d+", "N", x) for x in log.read_text(errors="replace").splitlines() if x.strip()]
    print("== what the program wrote", *sorted(set(lines))[:60], sep="\n", flush=True)
print("== all is well" if not bad else f"== {bad} BAD", flush=True)
sys.exit(bool(bad))
