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

chrome.get(address)
time.sleep(8)
chrome.save_screenshot(f"{out}/start.png")
if read("data-failed"):
    good = False
    print("start:", read("data-failed"))
log("start")
chrome.quit()
print(open(f"{out}/bench.json").read())
sys.exit(0 if good else 1)
