"""Opens the browser version in Chrome, runs its own speed test and keeps what it says."""
import functools, http.server, json, sys, threading, time
from selenium import webdriver

site, out = sys.argv[1], sys.argv[2]


class Files(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Files, directory=site))
threading.Thread(target=server.serve_forever, daemon=True).start()
options = webdriver.ChromeOptions()
# No graphics card on this machine: the processor draws, which is far slower than a real one.
for flag in ["--headless=new", "--no-sandbox", "--use-angle=swiftshader", "--enable-unsafe-swiftshader",
             "--ignore-gpu-blocklist", "--window-size=1280,800"]:
    options.add_argument(flag)
options.set_capability("goog:loggingPrefs", {"browser": "ALL"})
chrome = webdriver.Chrome(options=options)
good = True


def read(name):
    return chrome.execute_script("return document.documentElement.getAttribute(arguments[0])", name)


def log(name):
    with open(f"{out}/{name}.console.log", "w") as file:
        for line in chrome.get_log("browser"):
            file.write(f"{line['level']} {line['message']}\n")


address = f"http://127.0.0.1:{server.server_port}/"
chrome.get(address + "?bench")
until = time.time() + 240
while time.time() < until and not read("data-report") and not read("data-failed"):
    time.sleep(0.5)
report, failed = read("data-report"), read("data-failed")
chrome.save_screenshot(f"{out}/bench.png")
log("bench")
with open(f"{out}/bench.json", "w") as file:
    file.write(report or json.dumps({"error": failed or "no report after 240 s"}))
good &= bool(report) and not failed and not json.loads(report).get("error")

# ---- saving, and the size ----
from selenium.webdriver.common.action_chains import ActionChains
from selenium.webdriver.common.by import By
from selenium.webdriver.common.keys import Keys

FILES = """
const done = arguments[0];
const ask = indexedDB.open("squiggle", 1);
ask.onsuccess = () => {
  const store = ask.result.transaction("files").objectStore("files"), names = store.getAllKeys(), all = store.getAll();
  all.onsuccess = () => done(Object.fromEntries(names.result.map((n, i) => [n, new TextDecoder().decode(all.result[i].bytes)])));
};
ask.onerror = () => done({});
"""


def check(name, fine, more=""):
    global good
    good &= bool(fine)
    print(("ok   " if fine else "FAIL ") + name, more)


def picture(name):
    chrome.save_screenshot(f"{out}/{name}.png")


def keys(*some):
    ActionChains(chrome).send_keys(*some).perform()


def fills():
    return chrome.execute_script("const c = document.getElementById('canvas').getBoundingClientRect(); return [c.width, c.height, innerWidth, innerHeight]")


def stored(text, seconds=15):
    until = time.time() + seconds
    while time.time() < until:
        files = chrome.execute_async_script(FILES)
        if any(text in all for name, all in files.items() if "/pages/" in name):
            return files
        time.sleep(0.5)
    return None


def without_account():
    """The opening page asks for an account first: "Continue without an account", in the middle near the bottom."""
    canvas = chrome.find_element(By.ID, "canvas")
    ActionChains(chrome).move_to_element_with_offset(canvas, 0, int(canvas.size["height"] / 2) - 34).click().perform()
    time.sleep(3)


chrome.get(address)
time.sleep(5)
picture("start")
check("starts", not read("data-failed"), read("data-failed") or "")
w, h, iw, ih = fills()
check("fills the tab", abs(w - iw) < 2 and abs(h - ih) < 2, f"{w}x{h} in {iw}x{ih}")
chrome.set_window_size(1600, 1000)
time.sleep(1.5)
w, h, iw, ih = fills()
check("follows a new size", abs(w - iw) < 2 and abs(h - ih) < 2, f"{w}x{h} in {iw}x{ih}")
picture("large")
without_account()
picture("clicked")
keys("written in the browser ")
files = stored("written in the browser")
check("saves what is typed", files, "" if files else str(sorted(chrome.execute_async_script(FILES)))[:600])
picture("typed")
chrome.refresh()
time.sleep(5)
picture("again")
check("is still there after loading again", stored("written in the browser", 2))
check("nothing went wrong", not read("data-failed"), read("data-failed") or "")
log("start")
chrome.quit()

# ---- two browsers and the real server ----
import os, subprocess, tempfile, urllib.request

data = tempfile.mkdtemp()
binary = os.environ["NOTES_SERVER"]


def token(name):
    return subprocess.run([binary, "--data", data, "token", "add", name], check=True, capture_output=True, text=True).stdout.strip()


first, second = token("first"), token("second")
served = subprocess.Popen([binary, "--data", data, "serve", "--listen", "127.0.0.1:8484", "--web", sys.argv[3]])
time.sleep(1)
address = "http://127.0.0.1:8484/"
JOIN = """
const [text, done] = arguments;
const ask = indexedDB.open("squiggle", 1);
ask.onupgradeneeded = () => ask.result.createObjectStore("files");
ask.onsuccess = () => {
  const change = ask.result.transaction("files", "readwrite");
  change.objectStore("files").put({ time: Date.now(), bytes: new TextEncoder().encode(text) }, "/notes-speedtest-slint/sync/server.json");
  change.oncomplete = () => { ask.result.close(); done(true); };
};
"""


def device(key):
    """A browser of its own that has joined. Our own files, without the app in them, set it up."""
    global chrome
    chrome = webdriver.Chrome(options=options)
    chrome.set_script_timeout(30)
    chrome.get(address + "disk.js")
    chrome.execute_async_script(JOIN, json.dumps({"address": address, "token": key}))
    chrome.get(address)
    time.sleep(5)
    without_account()
    return chrome


def on_server(words, seconds=40):
    until = time.time() + seconds
    while time.time() < until:
        ask = urllib.request.Request(address + "v1/search?q=" + words.replace(" ", "%20"), headers={"authorization": "Bearer " + first})
        if json.load(urllib.request.urlopen(ask)):
            return True
        time.sleep(1)
    return False


def type_here(text):
    canvas = chrome.find_element(By.ID, "canvas")
    ActionChains(chrome).move_to_element_with_offset(canvas, 200, 0).click().perform()
    time.sleep(0.5)
    keys(text)


a = device(first)
picture("sync-a")
type_here("alpha from one ")
check("the first browser sends", on_server("alpha from one"))
picture("sync-a-typed")
b = device(second)
check("the second browser gets it", stored("alpha from one", 40))
picture("sync-b")
type_here("beta from two ")
check("the second browser sends", on_server("beta from two"))
log("sync-b")
chrome = a
check("the first browser gets it", stored("beta from two", 40))
picture("sync-a-after")
check("nothing went wrong in both", not any(x.execute_script("return document.documentElement.getAttribute('data-failed')") for x in (a, b)))
log("sync-a")
chrome_files = a.execute_async_script(FILES)
a.quit()
b.quit()

# ---- a browser that logs in ----


def connected():
    """The devices that may connect, by name."""
    lines = subprocess.run([binary, "--data", data, "token", "list"], check=True, capture_output=True, text=True).stdout.splitlines()
    return [line.split("\t")[0] for line in lines if "revoked" not in line]


def all_files():
    return chrome.execute_async_script(FILES)


def until(what, seconds=40):
    end = time.time() + seconds
    while time.time() < end:
        found = what()
        if found:
            return found
        time.sleep(0.5)
    return None


def titles(files):
    return sorted(page["title"] for page in json.loads(files.get("/notes-speedtest-slint/library.json", '{"pages": []}'))["pages"])


def press_log_in(name, password):
    keys(name, Keys.TAB, password, Keys.ENTER)


maker = os.path.join(os.path.dirname(binary), "examples", "account")
subprocess.run([maker, "127.0.0.1:8484", "robin@example.com", first, "Robin"], input="a long password\n", check=True, text=True)
before = titles(chrome_files)
chrome = webdriver.Chrome(options=options)
chrome.set_script_timeout(30)
chrome.get(address)
time.sleep(6)
picture("login")
press_log_in("robin@example.com", "not the password")
time.sleep(3)
picture("login-wrong")
check("a wrong password stays outside", "/notes-speedtest-slint/account.json" not in all_files() and len(connected()) == 2)
chrome.refresh()
time.sleep(6)
press_log_in(" Robin@example.com", "a long password")
inside = until(lambda: all_files().get("/notes-speedtest-slint/account.json"))
check("the right one lets in", inside, inside or "")
time.sleep(4)
picture("login-in")
mine = all_files()
check("the notes are there", any("alpha from one" in text for name, text in mine.items() if "/pages/" in name))
check("and nothing else", titles(mine) == before, f"{titles(mine)} and not {before}")
check("no password is kept", not any("a long password" in text for text in mine.values()))
check("it is a device of its own", len(connected()) == 3, str(connected()))
type_here("gamma from three ")
check("what it types is sent", on_server("gamma from three"))
chrome.refresh()
time.sleep(6)
picture("login-again")
check("it stays logged in", stored("gamma from three", 2))
check("nothing was added on the server", titles(all_files()) == before, str(titles(all_files())))
# The arrow at the foot of the sidebar opens the menu with "Log out".
canvas = chrome.find_element(By.ID, "canvas")
w, h = canvas.size["width"], canvas.size["height"]
ActionChains(chrome).move_to_element_with_offset(canvas, 80 - int(w / 2), int(h / 2) - 20).click().perform()
time.sleep(1)
picture("login-menu")
keys(Keys.ESCAPE)
check("nothing went wrong after the login", not read("data-failed"), read("data-failed") or "")
log("login")
chrome.quit()
served.terminate()
print(open(f"{out}/bench.json").read())
sys.exit(0 if good else 1)
