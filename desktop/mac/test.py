"""Runs the real window through its test door against a small web server: test.py TEST.app RELEASE.app
Each check prints a line; pictures go to $OUT."""
import http.server, json, os, pathlib, queue, re, stat, subprocess, sys, tempfile, threading, time

TEST, RELEASE = (pathlib.Path(p) for p in sys.argv[1:3])
OUT = pathlib.Path(os.environ.get("OUT", "/tmp/pane-out"))
HOME = pathlib.Path.home()
CANARY = "zebra%dquartz" % os.getpid()
bad = 0
BEGAN = time.time()


def check(ok, what, more=""):
    global bad
    bad += not ok
    print("%s %4d %s%s" % ("ok " if ok else "BAD", time.time() - BEGAN, what, "" if ok and not more else "  [%s]" % (more,)), flush=True)
    return ok


# ---- the web ----

WORDS = " ".join(["The paper was printed at night and sold in the street before the sun was up."] * 6)
ARTICLE = """<!doctype html><meta charset=utf-8><title>A long article</title><link rel=icon href=/icon.png>
<body style="margin:0;font:17px/1.6 sans-serif"><a href=/two style="display:block;height:90px;background:#e8eef8;padding:20px">Next page</a>
<div style="max-width:700px;margin:auto"><h1>A long article</h1>""" + "".join("<h2>Part %d</h2><p>%s</p>" % (i, WORDS) for i in range(1, 30)) + "</div>"
TWO = ARTICLE.replace("A long article", "The second article")
APP = """<!doctype html><meta charset=utf-8><title>Loading</title><div id=root></div><script>
document.title='Made by script';const r=document.getElementById('root');
r.innerHTML='<h1 style="font:600 28px system-ui;margin:40px">Made by script</h1><p style="margin:40px">'+navigator.userAgent+'</p><a id=x href=/two target=_blank>open</a><input id=t>';
fetch('/data').then(x=>x.text()).then(t=>{r.insertAdjacentHTML('beforeend','<p style="margin:40px">'+t+'</p>')});
</script>"""
SECRET = "<!doctype html><title>%s</title><h1>%s</h1><div id=r></div><script>localStorage.k='%s';document.cookie='c=%s;max-age=99999';r.textContent='x';fetch('/data')</script>" % ((CANARY,) * 4)
hits = []


class Web(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        hits.append((self.path, dict(self.headers)))
        p = self.path.split("?")[0]
        kind, extra = "text/html; charset=utf-8", {}
        body = {"/": ARTICLE, "/two": TWO, "/app": APP, "/child": "<title>Child</title><script>document.title=window.opener?'Has opener':'No opener'</script>",
                "/data": "Data from the server", "/secret": SECRET}.get(p)
        if p == "/icon.png":
            kind, body = "image/png", ICON
        if p == "/file.bin":
            kind, body, extra = "application/octet-stream", b"0123456789" * 1000, {"Content-Disposition": 'attachment; filename="../pane file.bin"'}
        if p == "/lock":
            if "Authorization" in self.headers:
                body = "<title>Unlocked</title>"
            else:
                self.send_response(401)
                self.send_header("WWW-Authenticate", 'Basic realm="test"')
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
        if body is None:
            self.send_error(404)
            return
        body = body.encode() if isinstance(body, str) else body
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        for k, v in extra.items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


ICON = (pathlib.Path(__file__).parents[2] / "assets/logo.png").read_bytes()
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Web)
threading.Thread(target=server.serve_forever, daemon=True).start()
WEB = "http://127.0.0.1:%d" % server.server_port


# ---- the program ----

class Pane:
    def __init__(self, data, *args):
        self.data = pathlib.Path(data)
        self.p = subprocess.Popen([TEST / "Contents/MacOS/Pane", "--data", str(data), *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=dict(os.environ, PANE_DOOR="1"))
        self.q = queue.Queue()
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for l in self.p.stdout:
            self.q.put(l)
        self.q.put(None)

    def say(self, order, wait=30):
        try:
            self.p.stdin.write(order + "\n")
            self.p.stdin.flush()
            l = self.q.get(timeout=wait)
        except (queue.Empty, BrokenPipeError):
            l = None
        if l is None:
            check(False, "the program answers to " + order, "ended with %s" % self.p.poll())
            raise SystemExit(1)
        return json.loads(l)

    @property
    def state(self):
        return self.say("state")

    def tab(self):
        s = self.state
        return s["tabs"][s["active"]]

    def until(self, f, secs=20):
        end = time.time() + secs
        while True:
            s = self.state
            if f(s, s["tabs"][s["active"]]):
                return s
            if time.time() > end:
                return None
            time.sleep(0.2)

    def quit(self):
        self.say("quit")
        try:
            return self.p.wait(15) == 0
        except subprocess.TimeoutExpired:
            self.p.kill()
            return False

    def shot(self, name):
        """The window with what floats over it, as it is on the screen."""
        time.sleep(0.5)
        x, y, w, h = self.state["place"]
        f = OUT / (name + ".png")
        subprocess.run(["screencapture", "-x", "-R%d,%d,%d,%d" % (x - 12, y - 6, w + 24, h + 24), str(f)])
        if not f.exists():
            self.say("shot %s" % f)
            print("   (%s is as the window draws itself)" % name)
        # Without the shades of the screen, and also where no picture of it may be taken.
        return f

    def spot(self, words):
        for w, (x, y, a, b) in self.state["spots"]:
            if w.startswith(words):
                return x + a / 2, y + b / 2
        return None

    def click(self, words):
        p = self.spot(words)
        if not p:
            return False
        self.say("click %f %f" % p)
        return True


def footprint(pids):
    t = 0.0
    parts = []
    for p in pids:
        r = subprocess.run(["sudo", "-n", "footprint", str(p)], capture_output=True, text=True).stdout
        m = re.search(r"phys_footprint: ([\d.]+) ([KMG]B)", r) or re.search(r"Footprint: ([\d.]+) ([KMG]B)", r)
        n = float(m[1]) * {"KB": 1 / 1024, "MB": 1, "GB": 1024}[m[2]] if m else 0
        name = subprocess.run(["ps", "-o", "comm=", "-p", str(p)], capture_output=True, text=True).stdout.strip().split("/")[-1]
        t += n
        parts.append("%s %.0f" % (name.replace("com.apple.WebKit.", ""), n))
    return "%.0f MB (%s)" % (t, ", ".join(parts))


def webkit():
    r = subprocess.run(["pgrep", "-f", "com.apple.WebKit"], capture_output=True, text=True).stdout.split()
    return {int(x) for x in r}


def holds(root, what):
    """Files under `root`, written since the test began, with these words in them or in their name."""
    found = []
    for d, _, files in os.walk(root):
        for f in files:
            p = os.path.join(d, f)
            try:
                s = os.lstat(p)
                if not stat.S_ISREG(s.st_mode) or s.st_mtime < BEGAN - 5:
                    continue
                b = open(p, "rb").read()
            except OSError:
                continue
            if what.encode() in b or what.encode("utf-16-le") in b or what in p:
                found.append(p)
    return found


def late():
    print("BAD the test takes too long", flush=True)
    os._exit(1)


clock = threading.Timer(840, late)
clock.daemon = True
clock.start()
tmp = pathlib.Path(tempfile.mkdtemp())
data = tmp / "data"
before = webkit()
a = Pane(data)
s = a.until(lambda s, t: True)
check(s and not s["engine"], "WebKit has not started for an empty tab")
check(oct(data.stat().st_mode & 0o777) == "0o700", "the data folder is for this user only")
a.say("look light")
a.shot("empty")

# ---- the reading engine ----
a.say("open %s/" % WEB)
s = a.until(lambda s, t: t["title"] == "A long article" and not t["loading"])
t = a.tab()
check(s and t["press"] and "sold in the street" in (a.state["text"] or ""), "an article opens in the reading engine", t)
check(not webkit() - before and not a.state["engine"], "without WebKit")
check(a.state["field"] == WEB + "/", "the address is in the field", a.state["field"])
check(a.until(lambda s, t: "127.0.0.1" in s["icons"], 5), "its icon is known", a.state["icons"])
a.shot("article")
a.say("key space")
check(a.until(lambda s, t: s["top"] and s["top"] > 100, 5), "the space bar scrolls", a.state["top"])
a.say("scroll -100000")
a.until(lambda s, t: s["top"] == 0, 5)
a.say("click 700 130")
check(a.until(lambda s, t: t["title"] == "The second article"), "a click follows a link", a.tab()["title"])
a.click("Back")
check(a.until(lambda s, t: t["title"] == "A long article"), "the Back button goes back", a.tab()["title"])

# ---- WebKit ----
a.say("run NewTab")
check(a.state["editing"], "a new tab waits for an address", a.state["focus"])
a.say("type %s/app" % WEB)
a.say("key return")
s = a.until(lambda s, t: t["title"] == "Made by script" and not t["loading"])
check(s and not a.tab()["press"], "a page made by script is handed over to WebKit, which reports its title", a.tab())
check(a.until(lambda s, t: "View" in s["focus"] and "Text" not in s["focus"], 3), "the page has the keys", a.state["focus"])
check(a.say("js navigator.globalPrivacyControl === true ? 'yes' : 'no'")["value"] == "yes", "sites are told not to sell data")
ua = a.say("js navigator.userAgent")["value"]
check("Safari/" in ua and "Version/" in ua, "it calls itself Safari", ua)
check(a.say("js document.body.innerText")["value"].find("Data from the server") >= 0, "its script gets data")
a.shot("app")

PROBE = "js fetch('https://www.google-analytics.com/analytics.js',{mode:'no-cors'}).then(()=>document.title='probe: came',()=>document.title='probe: blocked');1"
a.until(lambda s, t: s["rules"], 10)
check(bool(a.state["rules"]), "WebKit has rules", a.state["rules"])
a.say(PROBE)
check(a.until(lambda s, t: t["title"] == "probe: blocked", 15), "a tracker is blocked in WebKit", a.tab()["title"])
a.say("act site")
a.until(lambda s, t: t["title"] == "Made by script" and not t["loading"], 10)
a.say(PROBE)
check(a.until(lambda s, t: t["title"] == "probe: came", 15), "and comes when blocking is off for the site", a.tab()["title"])
a.say("act site")
a.until(lambda s, t: t["title"] == "Made by script" and not t["loading"], 10)

n = len(a.state["tabs"])
a.say("js window.open('/child'); 1")
check(a.until(lambda s, t: len(s["tabs"]) == n + 1 and any(x["title"] == "Has opener" for x in s["tabs"])), "a window that a page opens is a tab that knows its opener", [x["title"] for x in a.state["tabs"]])
if len(a.state["tabs"]) > n:
    a.say("run CloseTab")
a.until(lambda s, t: t["title"] == "Made by script", 5)

a.say("js setTimeout(()=>{document.title='asked: '+confirm('Shall I?')},50);1")
if check(a.until(lambda s, t: s["alert"], 5), "a question of a page is a sheet"):
    a.shot("question")
    a.say("answer OK")
    check(a.until(lambda s, t: t["title"] == "asked: true", 5), "and gets its answer", a.tab()["title"])

a.say("js location.href='/lock';1")
if check(a.until(lambda s, t: s["alert"] and "asks for a name" in s["alert"], 5), "a site that wants a password asks for it", a.state["alert"]):
    a.say("type someone")
    a.shot("login")
    a.say("answer Sign In")
    check(a.until(lambda s, t: t["title"] == "Unlocked", 5), "and gets it", a.tab()["title"])
a.click("Back")
a.until(lambda s, t: t["title"] == "Made by script" and not t["loading"], 5)

downloads = HOME / "Downloads"
for f in downloads.glob("*pane file*"):
    f.unlink()
for i in (1, 2):
    a.say("js location.href='/file.bin';1")
    end = time.time() + 10
    while time.time() < end and len([f for f in downloads.glob("*pane file*") if f.stat().st_size == 10000]) < i:
        time.sleep(0.2)
got = sorted(f.name for f in downloads.glob("*pane file*"))
check(len(got) == 2 and all((downloads / f).stat().st_size == 10000 for f in got), "downloads land in Downloads and replace nothing", got)
a.shot("download")

# ---- the tab menu ----
for u in ("https://en.wikipedia.org/wiki/Newspaper", "https://doc.rust-lang.org/book/", "https://example.com/"):
    a.say("run NewTab")
    a.say("go " + u)
    a.until(lambda s, t: t["title"] and not t["loading"] and t["title"] != "New tab" and s["icons"], 40)
    time.sleep(1)
    if "rust" in u:
        a.shot("book")
    if "wikipedia" in u:
        t = a.tab()
        check(t["press"] and t["title"].startswith("Newspaper"), "Wikipedia opens in the reading engine", t)
        print("   memory with Wikipedia, and one page in WebKit behind it: " + footprint([a.p.pid, *sorted(webkit() - before)]))
        a.shot("wikipedia")
a.say("run CloseTab")
a.say("run CloseTab")
a.until(lambda s, t: "Newspaper" in t["title"], 5)
a.say("key a cmd+shift")
s = a.until(lambda s, t: s["menu"], 5)
check(s, "Cmd+Shift+A opens the tab menu")
a.shot("tabmenu")
a.say("shotmenu %s" % (OUT / "tabmenu-alone.png"))
m = a.state["menu"] or []
check("Search tabs" in m and any(l.startswith("Recently Closed") for l in m) and any("example.com" in l or "Example" in l for l in m), "it shows what was closed last", m)
a.say("pick Open Tabs")
check(a.until(lambda s, t: s["menu"] and any(l.startswith("Made by script") or "127.0.0.1" in l for l in s["menu"]), 3), "Open Tabs folds open, and the menu stays", a.state["menu"])
a.shot("tabmenu-open")
a.say("look dark")
a.until(lambda s, t: s["dark"], 3)
a.shot("tabmenu-dark")
a.say("shotmenu %s" % (OUT / "tabmenu-alone-dark.png"))
a.say("look light")
check(a.say("type rust")["ok"], "the search field has the keys")
s = a.until(lambda s, t: s["menu"] and not any("127.0.0.1" in l for l in s["menu"]), 3)
check(s and any("Rust" in l for l in s["menu"]), "searching leaves what was asked for", a.state["menu"])
check(a.say("type ")["ok"], "and the field keeps the keys")
a.shot("tabmenu-search")
a.say("key down")
a.say("key up")
a.say("key return")
check(a.until(lambda s, t: "rust-lang" in t["url"] and not s["menu"]), "arrows and Return open the closed tab again", a.tab()["url"])
a.say("run Tabs")
a.say("key escape")
check(a.until(lambda s, t: s["menu"] is None, 3), "Escape closes the menu")
a.say("run CloseTab")
a.say("key t cmd+shift")
check(a.until(lambda s, t: "rust-lang" in t["url"], 5), "Cmd+Shift+T reopens the closed tab", a.tab()["url"])

# ---- vertical tabs, groups, workspaces ----
a.say("group Reading")
a.shot("group")
a.say("run Tabs")
a.say("pick Turn on vertical tabs")
check(a.until(lambda s, t: s["vertical"], 3), "vertical tabs turn on")
a.shot("vertical")
a.say("look dark")
a.until(lambda s, t: s["dark"], 3)
a.shot("vertical-dark")
a.say("run VerticalTabs")
a.shot("dark")
a.say("look light")
check(a.until(lambda s, t: not s["vertical"] and not s["dark"], 3), "and off")
n = len(a.state["tabs"])
a.say("run Tabs")
a.say("pick Manage workspaces")
a.shot("spaces")
a.say("pick New workspace")
s = a.until(lambda s, t: s["alert"], 5)
check(s and len(s["tabs"]) == 1, "a new workspace has one empty tab, and asks for its name", s and s["alert"])
a.shot("space-name")
a.say("type Work")
a.say("answer OK")
a.until(lambda s, t: not s["alert"], 3)
a.say("run Tabs")
a.say("pick Manage workspaces")
check(a.until(lambda s, t: s["menu"] and any(l.startswith("Work, Open now") for l in s["menu"]), 3), "it has the name", a.state["menu"])
a.shot("spaces-two")
a.say("pick Main")
check(a.until(lambda s, t: len(s["tabs"]) == n, 5), "the first workspace comes back with its tabs", len(a.state["tabs"]))

# ---- the rest of the window ----
a.say("run Find")
a.say("type the")
a.shot("find")
a.say("key escape")
a.say("unload")
check(a.until(lambda s, t: not any(x["live"] for x in s["tabs"] if x["url"].endswith("/app")), 5), "a tab that nobody looks at loses its view", a.state["tabs"])
i = next((i for i, x in enumerate(a.state["tabs"]) if x["url"].endswith("/app")), None)
if check(i is not None, "the page in WebKit is still a tab"):
    a.say("run Tabs")
    a.say("pick Open Tabs") if not any(l.startswith("Made") or l.startswith("asked") or l.startswith("probe") for l in a.state["menu"] or []) else None
    title = a.state["tabs"][i]["title"]
    a.say("pick " + title)
    check(a.until(lambda s, t: t["url"].endswith("/app") and t["live"] and not t["loading"] and t["title"] == "Made by script"), "and comes back when it is chosen", a.tab())
a.say("run Full")

a.say("run NewTab")
a.say("go https://expired.badssl.com/")
s = a.until(lambda s, t: s["note"] or (t["live"] and not t["loading"] and t["title"] == "expired.badssl.com"), 40)
s = a.state
check("expired.badssl.com" != s["tabs"][s["active"]]["title"] and (s["note"] or not s["text"]), "a certificate out of date is refused", (s["note"], s["tabs"][s["active"]]["title"]))
time.sleep(3)
a.shot("certificate")
a.say("run CloseTab")

second = subprocess.run([TEST / "Contents/MacOS/Pane", "--data", str(data), WEB + "/two"], timeout=20)
check(second.returncode == 0 and a.until(lambda s, t: t["url"] == WEB + "/two", 10), "a second start hands its address to the first", a.tab()["url"])
check(oct(data.stat().st_mode & 0o777) == "0o700", "the data folder is still for this user only")
a.say("act clear")
if check(a.until(lambda s, t: s["alert"], 5), "clearing data asks first"):
    a.say("answer Clear")
    time.sleep(1)
urls = [x["url"] for x in a.state["tabs"]]
check(a.quit(), "it ends well")

# ---- again, and YouTube ----
time.sleep(1)
before = webkit()
a = Pane(data)
s = a.until(lambda s, t: True)
check([x["url"] for x in s["tabs"]] == urls, "the tabs are back after a new start", [x["url"] for x in s["tabs"]])
a.say("run NewTab")
a.say("go https://en.wikipedia.org/wiki/Newspaper")
a.until(lambda s, t: "Newspaper" in t["title"] and not t["loading"], 40)
time.sleep(4)
print("   memory with Wikipedia: " + footprint([a.p.pid, *sorted(webkit() - before)]))
a.say("go https://www.youtube.com/")
s = a.until(lambda s, t: "YouTube" in t["title"] and not t["loading"], 60)
check(s and not a.tab()["press"], "YouTube opens in WebKit", a.tab())
time.sleep(8)
print("   memory with YouTube: " + footprint([a.p.pid, *sorted(webkit() - before)]))
a.shot("youtube")
f = data / "filters/webkit"
for _ in range(90):
    if (a.state["rules"] or "").startswith("full") or (f.exists() and a.state["rules"] not in (None, "starter")):
        break
    time.sleep(1)
print("   rules of WebKit: %s; %s" % (a.state["rules"], sorted(p.name for p in (data / "filters").glob("*"))))
check(a.state["rules"] not in (None, "starter"), "the full lists are in use")
# The menu with the dots. While it is open the program still answers.
a.click("Menu")
a.shot("menu")
a.say("key escape")
time.sleep(1)
check(a.quit(), "it ends well")

# ---- a private window ----
places = [HOME / "Library" / d for d in ("WebKit", "Caches", "Saved Application State", "HTTPStorages", "Preferences", "Cookies", "Containers", "Application Support")] + [data, tmp, pathlib.Path(tempfile.gettempdir()).parent]
b = Pane(data, "--private", WEB + "/secret")
s = b.until(lambda s, t: t["title"] == CANARY and not t["loading"])
check(s and not b.tab()["press"], "a private window opens a page", b.tab())
b.say("run NewTab")
b.say("go %s/two?%s" % (WEB, CANARY))
b.until(lambda s, t: t["title"] == "The second article" and not t["loading"])
b.shot("private")
b.say("look dark")
b.shot("private-dark")
b.say("look light")
check(b.say("state")["closed"] == 0 and b.quit(), "and ends")
time.sleep(2)
left = sorted({p for d in places for p in holds(d, CANARY)})
check(not left, "it leaves nothing on the disk", left)
# The same search finds what an ordinary window leaves, or it would prove nothing.
c = Pane(tmp / "other", WEB + "/secret")
c.until(lambda s, t: t["title"] == CANARY and not t["loading"])
time.sleep(2)
c.quit()
left = sorted({p for d in places for p in holds(d, CANARY)})
check(bool(left), "where an ordinary window leaves traces", [p.replace(str(HOME), "~") for p in left][:6])

# ---- the release ----
lsreg = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
subprocess.run([lsreg, "-u", str(TEST)])
subprocess.run([lsreg, "-f", str(RELEASE)])
hits.clear()
subprocess.run(["open", "-a", str(RELEASE), WEB + "/two?system"])
end = time.time() + 20
while time.time() < end and not any(p == "/two?system" for p, _ in hits):
    time.sleep(0.3)
check(any(p == "/two?system" for p, _ in hits), "the release opens an address that the system hands it", [p for p, _ in hits])
time.sleep(4)
subprocess.run(["screencapture", "-x", str(OUT / "release.png")])
r = subprocess.run(["pgrep", "-f", str(RELEASE)], capture_output=True, text=True).stdout.split()
check(bool(r), "and keeps running")
for p in r:
    subprocess.run(["kill", p])
print("%d bad" % bad)
sys.exit(bad > 0)
