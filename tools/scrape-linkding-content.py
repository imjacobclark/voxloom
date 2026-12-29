"""Render Linkding URLs in a real Firefox session, then export readable HTML."""
import html
import json
import os
from pathlib import Path
import time
from urllib.parse import urlsplit

from selenium import webdriver
from selenium.common.exceptions import TimeoutException, WebDriverException
from selenium.webdriver.firefox.options import Options
from selenium.webdriver.firefox.service import Service
from selenium.webdriver.support.ui import WebDriverWait

output = Path(os.environ["VOXLOOM_LINKDING_EXPORT"])
profile = output / ".firefox-profile"
profile.mkdir(mode=0o700, exist_ok=True)
profile.chmod(0o700)
RETRY_SECONDS = 6 * 60 * 60
EXTRACTOR_VERSION = 2

# innerText returns text from Firefox's rendered layout, including JavaScript-created
# content. Keep semantic headings and body blocks, excluding unrelated navigation.
EXTRACT = """
const visible = element => {
  const style = window.getComputedStyle(element);
  return style.visibility !== 'hidden' && style.display !== 'none' &&
    element.getClientRects().length > 0 && !element.closest(
      'nav, footer, aside, form, button, [aria-hidden=true], [role=navigation], [role=banner], [role=contentinfo], [role=dialog]'
    );
};
const candidates = Array.from(document.querySelectorAll('article, main, [role=main]')).filter(visible);
const root = candidates.sort((a, b) => b.innerText.length - a.innerText.length)[0] || document.body;
if (!root) return [];
const blocks = Array.from(root.querySelectorAll('h1,h2,h3,h4,h5,h6,p,li,pre,blockquote,td,dt,dd'))
  .filter(el => visible(el) && !el.parentElement?.closest('p,li,pre,blockquote,td,dt,dd'))
  .map(el => [el.tagName.toLowerCase(), el.innerText.trim()])
  .filter(([, text]) => text);
if (blocks.length) return blocks;
return [['p', root.innerText.trim()]];
"""


def atomic_json(path, data):
    tmp = path.with_suffix(path.suffix + ".partial")
    tmp.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
    tmp.replace(path)


def load_json(path, default):
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else default


def start_browser():
    options = Options()
    options.binary_location = os.environ["VOXLOOM_FIREFOX"]
    options.add_argument("-profile")
    options.add_argument(str(profile))
    # Use a normal headed Firefox window inside a private virtual desktop.
    options.page_load_strategy = "eager"
    browser = webdriver.Firefox(service=Service(os.environ["VOXLOOM_GECKODRIVER"]), options=options)
    browser.set_window_size(1440, 1000)
    browser.set_page_load_timeout(90)
    browser.set_script_timeout(30)
    return browser


def render(browser, entry):
    url = entry["url"]
    if urlsplit(url).scheme not in ("http", "https"):
        raise ValueError("Only HTTP(S) bookmarks can be rendered")
    try:
        browser.get(url)
    except TimeoutException:
        # Some pages leave background requests open. Continue if the document is rendered.
        browser.execute_script("window.stop()")
    WebDriverWait(browser, 30).until(lambda driver: driver.execute_script(
        "return document.readyState !== 'loading' && document.body && document.body.innerText.trim().length > 40"
    ))
    # Let asynchronous rendering settle, and scroll to trigger lazy-loaded sections.
    time.sleep(3)
    for _ in range(12):
        bottom = browser.execute_script("""
          const previous = window.scrollY;
          window.scrollBy(0, Math.max(window.innerHeight * 0.85, 600));
          return previous === window.scrollY || window.scrollY + window.innerHeight >= document.documentElement.scrollHeight - 5;
        """)
        time.sleep(0.7)
        if bottom:
            break
    browser.execute_script("window.scrollTo(0, 0)")
    time.sleep(1)
    blocks = browser.execute_script(EXTRACT)
    title = entry["title"] or browser.title or url
    if browser.title.strip().lower() in ("just a moment...", "access denied", "attention required! | cloudflare"):
        raise ValueError("Page requires access verification")
    rendered = []
    for tag, text in blocks:
        text = " ".join(text.split()) if tag != "pre" else text.strip()
        if not text or text == title:
            continue
        name = tag if tag in ("h1", "h2", "h3", "h4", "h5", "h6", "pre") else "p"
        rendered.append(f"<{name}>{html.escape(text)}</{name}>")
    if sum(len(block) for block in rendered) < 100:
        raise ValueError("No substantive rendered content")
    return f'<!doctype html><html lang="en"><head><meta charset="utf-8"><title>{html.escape(title)}</title></head><body><h1>{html.escape(title)}</h1>{"".join(rendered)}</body></html>'


def main():
    bookmarks = load_json(output / "bookmarks.json", [])
    cached = {entry["id"]: entry for entry in load_json(output / "manifest.json", [])}
    failures = load_json(output / "browser-failures.json", {})
    manifest = {}
    pending = []
    for bookmark in bookmarks:
        entry = dict(bookmark, file=f'{bookmark["id"]}.html', extractor_version=EXTRACTOR_VERSION)
        if cached.get(entry["id"]) == entry and (output / entry["file"]).is_file():
            manifest[entry["id"]] = entry
        else:
            pending.append(entry)
    atomic_json(output / "manifest.json", list(manifest.values()))
    if not pending:
        print(f"Firefox content: {len(manifest)} ready")
        return
    browser = None
    try:
        for entry in pending:
            key = str(entry["id"])
            failure = failures.get(key, {})
            if failure.get("url") == entry["url"] and time.time() - failure.get("at", 0) < RETRY_SECONDS:
                continue
            try:
                if browser is None:
                    browser = start_browser()
                content = render(browser, entry)
                path = output / entry["file"]
                temporary = path.with_suffix(".html.partial")
                temporary.write_text(content, encoding="utf-8")
                temporary.replace(path)
                manifest[entry["id"]] = entry
                failures.pop(key, None)
                atomic_json(output / "manifest.json", list(manifest.values()))
                print(f"Rendered Linkding bookmark {key} ({len(manifest)}/{len(bookmarks)} ready)", flush=True)
            except (WebDriverException, ValueError, OSError) as error:
                failures[key] = {"url": entry["url"], "at": time.time()}
                print(f"Firefox bookmark {key} did not produce readable content: {str(error)[:300]}", flush=True)
                if isinstance(error, WebDriverException) and browser is not None:
                    try:
                        browser.quit()
                    except WebDriverException:
                        pass
                    browser = None
            finally:
                atomic_json(output / "browser-failures.json", failures)
    finally:
        if browser is not None:
            browser.quit()
    print(f"Firefox content: {len(manifest)} ready, {len(bookmarks) - len(manifest)} pending or awaiting retry")


if __name__ == "__main__":
    main()
