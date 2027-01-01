"""Render Linkding URLs in a real Firefox session, then export readable HTML."""
import html
import hashlib
import json
import os
from pathlib import Path
import time
from urllib.parse import urlsplit, urldefrag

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
EXTRACTOR_VERSION = 6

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
const candidates = Array.from(document.querySelectorAll('article, main, [role=main], .markdown-body, [data-testid=tweetText], [itemprop=articleBody]')).filter(visible);
const readme = location.hostname === 'github.com' &&
  Array.from(document.querySelectorAll('#readme article, article.markdown-body')).find(visible);
const root = readme || candidates.sort((a, b) => b.innerText.length - a.innerText.length)[0] || document.body;
if (!root) return [];
const blocks = Array.from(root.querySelectorAll('h1,h2,h3,h4,h5,h6,p,li,pre,blockquote,td,dt,dd'))
  .filter(el => visible(el) && !el.parentElement?.closest('p,li,pre,blockquote,td,dt,dd'))
  .map(el => [el.tagName.toLowerCase(), el.innerText.trim()])
  .filter(([, text]) => text);
if (blocks.length && blocks.map(x => x[1]).join(' ').length >= 80) return blocks;
return root.innerText.trim().split(/\\n+/).filter(line => line.trim()).map(line => ['p', line.trim()]);
"""


class ExtractionError(ValueError):
    def __init__(self, kind, message):
        super().__init__(message)
        self.kind = kind


def requests():
    return {path.stem: load_json(path, {}) for path in (output / 'import-requests').glob('*.json')}


def content_hash(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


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


def visible_transcript(browser):
    """Only accept actual transcript text exposed by the rendered video page."""
    host = (urlsplit(browser.current_url).hostname or '').lower()
    if not (host == 'youtu.be' or host == 'youtube.com' or host.endswith('.youtube.com')):
        return None
    transcript = "return Array.from(document.querySelectorAll('ytd-transcript-segment-renderer .segment-text, ytd-transcript-segment-renderer yt-formatted-string.segment-text')).map(x=>x.innerText.trim()).filter(Boolean)"
    lines = browser.execute_script(transcript)
    if not lines:
        clicked = browser.execute_script("""
          const buttons = Array.from(document.querySelectorAll('button, [role=button]'));
          const button = buttons.find(b => b.getClientRects().length && /^(show transcript|transcript)$/i.test((b.innerText || b.getAttribute('aria-label') || '').trim()));
          if (button) { button.click(); return true; } return false;
        """)
        if clicked:
            try:
                lines = WebDriverWait(browser, 20).until(lambda driver: driver.execute_script(transcript))
            except TimeoutException:
                lines = []
    if lines:
        return [('p', line) for line in lines]
    raise ExtractionError('no_transcript', 'Video page has no publicly visible transcript')


def switch_to_space(browser):
    """Hugging Face Spaces publish their content inside a visible hosted app frame."""
    current = urlsplit(browser.current_url)
    if current.hostname != 'huggingface.co' or not current.path.startswith('/spaces/'):
        return

    def app_frame(driver):
        for frame in driver.find_elements('css selector', 'iframe[src]'):
            host = urlsplit(frame.get_attribute('src') or '').hostname or ''
            if host.endswith('.hf.space') and frame.is_displayed():
                return frame
        return False

    try:
        frame = WebDriverWait(browser, 30).until(app_frame)
        browser.switch_to.frame(frame)
    except TimeoutException as error:
        raise ExtractionError('load_timeout', 'Hugging Face Space did not expose its rendered app') from error


def render(browser, entry, crawl=True):
    url = entry["url"]
    if urlsplit(url).scheme not in ("http", "https"):
        raise ValueError("Only HTTP(S) bookmarks can be rendered")
    try:
        browser.get(url)
    except TimeoutException:
        # Some pages leave background requests open. Continue if the document is rendered.
        browser.execute_script("window.stop()")
    switch_to_space(browser)
    try:
        if crawl and is_contents_url(browser.current_url):
            WebDriverWait(browser, 45).until(lambda driver: driver.execute_script(
                "return document.readyState !== 'loading' && document.querySelectorAll('a[href]').length > 0"
            ))
            return render_contents(browser, entry)
        return render_document(browser, entry)
    finally:
        browser.switch_to.default_content()


def requires_fresh_render(url):
    parsed = urlsplit(url)
    return is_contents_url(url) or (parsed.hostname == "github.com" and len(parsed.path.strip("/").split("/")) == 2)


def is_contents_url(url):
    return urlsplit(url).path.rstrip('/').rsplit('/', 1)[-1].lower() in {
        'toc', 'contents', 'table-of-contents', 'toc.html', 'contents.html'
    }


def render_contents(browser, entry):
    """Follow the ordered, same-work chapter links of an explicit index."""
    origin = urlsplit(browser.current_url)
    prefix = origin.path.rstrip('/').rsplit('/', 1)[0] + '/'
    anchors = browser.execute_script("""
        return Array.from(document.querySelectorAll('a[href]'))
          .filter(a => a.getClientRects().length && !a.closest('nav, footer, aside, header'))
          .map(a => ({url:a.href,title:a.innerText.trim()}));
    """)
    chapters = {}
    for anchor in anchors:
        url = urldefrag(anchor['url']).url
        target = urlsplit(url)
        if (target.scheme, target.netloc) != (origin.scheme, origin.netloc):
            continue
        if not target.path.startswith(prefix) or target.path == origin.path or not anchor['title']:
            continue
        if target.path == prefix or is_contents_url(url) or target.path.endswith(('.pdf', '.zip', '.epub')):
            continue
        chapters.setdefault(url, anchor['title'])
    if not chapters or len(chapters) > 60:
        raise ExtractionError('incomplete_contents', 'Contents page has no bounded chapter list (maximum 60)')
    deadline = time.monotonic() + 3600
    maximum = int(os.getenv('VOXLOOM_MAX_TEXT_BYTES', '100000000'))
    sections = []
    total = 0
    for url, title in chapters.items():
        if time.monotonic() >= deadline:
            raise ExtractionError('incomplete_contents', 'Chapter crawl exceeded one hour')
        document = render(browser, {'url': url, 'title': title}, crawl=False)
        final = urlsplit(browser.current_url)
        if (final.scheme, final.netloc) != (origin.scheme, origin.netloc) or not final.path.startswith(prefix):
            raise ExtractionError('incomplete_contents', 'Chapter redirected outside the work')
        body = document.split('<body>', 1)[1].split('</body>', 1)[0]
        if len(body.split()) < 80 or 'only available in the' in body.lower():
            raise ExtractionError('incomplete_contents', f'Chapter unavailable or insufficient text: {title}')
        total += len(body.encode())
        if total > maximum:
            raise ExtractionError('incomplete_contents', 'Chapter crawl exceeded the text budget')
        sections.append(f'<section data-voxloom-chapter="{html.escape(title)}" data-source="{html.escape(url)}">{body}</section>')
    title = html.escape(entry['title'])
    return f'<!doctype html><html lang="en"><head><meta charset="utf-8"><title>{title}</title></head><body>{"".join(sections)}</body></html>'


def render_document(browser, entry):
    url = entry['url']
    try:
        WebDriverWait(browser, 45).until(lambda driver: driver.execute_script(
            "return document.readyState !== 'loading' && document.body && document.body.innerText.trim().length > 40"
        ))
    except TimeoutException:
        # A slow SPA may expose its document even after the load event expires.
        if not browser.execute_script("return Boolean(document.body && document.body.innerText.trim())"):
            raise ExtractionError('load_timeout', 'Firefox did not render readable page text within the load window')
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
    current = urlsplit(browser.current_url)
    github_repository = current.hostname == 'github.com' and len(current.path.strip('/').split('/')) == 2
    if github_repository:
        try:
            WebDriverWait(browser, 20).until(lambda driver: driver.execute_script("return Array.from(document.querySelectorAll('#readme article, article.markdown-body')).some(el => el.innerText.trim().length > 40)"))
        except TimeoutException:
            # A repository may genuinely lack a README. Reject the generic
            # search/navigation shell instead of generating from it.
            if not browser.execute_script("return Boolean(document.querySelector('#repo-content-pjax-container, [data-testid=repository-container], .repository-content'))"):
                raise ExtractionError('incomplete_repository', 'GitHub did not render the repository or its README')
    title = entry["title"] or browser.title or url
    if browser.title.strip().lower() in ("just a moment...", "access denied", "attention required! | cloudflare"):
        raise ExtractionError('access_blocked', 'Page requires access verification')
    if github_repository and not browser.execute_script("return Array.from(document.querySelectorAll('#readme article, article.markdown-body')).some(el => el.innerText.trim().length > 40)"):
        raise ExtractionError('incomplete_repository', 'GitHub repository has no substantive rendered README')
    blocks = visible_transcript(browser) or browser.execute_script(EXTRACT)
    rendered = []
    substantive = []
    for tag, text in blocks:
        text = " ".join(text.split()) if tag != "pre" else text.strip()
        if not text or text == title:
            continue
        name = tag if tag in ("h1", "h2", "h3", "h4", "h5", "h6", "pre") else "p"
        rendered.append(f"<{name}>{html.escape(text)}</{name}>")
        substantive.append(text)
    if len(' '.join(substantive)) < 45 or len(' '.join(substantive).split()) < 8:
        raise ExtractionError('no_text', 'No substantive rendered content')
    return f'<!doctype html><html lang="en"><head><meta charset="utf-8"><title>{html.escape(title)}</title></head><body><h1>{html.escape(title)}</h1>{"".join(rendered)}</body></html>'


def main():
    bookmarks = load_json(output / "bookmarks.json", [])
    cached = {entry["id"]: entry for entry in load_json(output / "manifest.json", [])}
    failures = load_json(output / "browser-failures.json", {})
    requested = requests()
    manifest = {}
    pending = []
    for bookmark in bookmarks:
        entry = dict(bookmark, file=f'{bookmark["id"]}.html', extractor_version=EXTRACTOR_VERSION)
        old = cached.get(entry["id"], {})
        request = requested.get(str(entry["id"]), {})
        retry = request.get('nonce') and request.get('nonce') not in (old.get('request_nonce'), failures.get(str(entry['id']), {}).get('request_nonce'))
        if (old.get("extractor_version") == EXTRACTOR_VERSION or not requires_fresh_render(entry["url"])) and old.get('url') == entry['url'] and old.get('title') == entry['title'] and (output / entry["file"]).is_file() and not (retry and (request.get('action') == 'refresh' or str(entry['id']) in failures)):
            manifest[entry["id"]] = {**entry, 'render_hash': content_hash(output / entry['file']), 'request_nonce': old.get('request_nonce')}
        else:
            if old and (output / old.get('file', '')).is_file():
                manifest[entry['id']] = old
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
            request = requested.get(key, {})
            nonce = request.get('nonce')
            fresh_request = nonce and nonce != failure.get('request_nonce') and nonce != cached.get(entry['id'], {}).get('request_nonce')
            if not fresh_request and failure.get('extractor_version') == EXTRACTOR_VERSION and failure.get("url") == entry["url"] and time.time() < failure.get('next_retry', failure.get('at', 0) + RETRY_SECONDS):
                continue
            try:
                if browser is None:
                    browser = start_browser()
                content = render(browser, entry)
                path = output / entry["file"]
                temporary = path.with_suffix(".html.partial")
                temporary.write_text(content, encoding="utf-8")
                temporary.replace(path)
                manifest[entry["id"]] = {**entry, 'render_hash': content_hash(path), 'request_nonce': nonce}
                failures.pop(key, None)
                atomic_json(output / "manifest.json", list(manifest.values()))
                print(f"Rendered Linkding bookmark {key} ({len(manifest)}/{len(bookmarks)} ready)", flush=True)
            except (WebDriverException, ValueError, OSError) as error:
                attempt = (failure.get('attempts', 0) if failure.get('url') == entry['url'] and not fresh_request else 0) + 1
                reason = getattr(error, 'msg', None) or str(error).strip() or type(error).__name__
                at = time.time()
                kind = getattr(error, 'kind', 'browser_error')
                delay = min(RETRY_SECONDS, 300 * 3 ** min(attempt - 1, 4))
                failures[key] = {'url': entry['url'], 'at': at, 'next_retry': at + delay, 'attempts': attempt, 'kind': kind, 'reason': reason[:240], 'request_nonce': nonce, 'extractor_version': EXTRACTOR_VERSION}
                print(f"Firefox bookmark {key} did not produce readable content: {kind}: {reason[:240]}", flush=True)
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
    try:
        main()
        atomic_json(output / 'render-health.json', {'state':'ok','at':time.time(),'run':os.environ.get('VOXLOOM_RENDER_RUN')})
    except Exception as error:
        atomic_json(output / 'render-health.json', {'state':'failed','at':time.time(),'run':os.environ.get('VOXLOOM_RENDER_RUN'),'reason':str(error)[:240]})
        raise
