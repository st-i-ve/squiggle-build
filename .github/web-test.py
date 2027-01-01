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
# The opening page asks for an account first. Without one it goes on.
canvas = chrome.find_element(By.ID, "canvas")
ActionChains(chrome).move_to_element_with_offset(canvas, 200, 0).click().perform()
time.sleep(1)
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
print(open(f"{out}/bench.json").read())
sys.exit(0 if good else 1)
