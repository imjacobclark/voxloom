"""Render Linkding URLs in a real Firefox session, then export readable HTML."""
import html
import base64
import hashlib
import json
import os
from pathlib import Path
import time
import re
from urllib.request import Request, urlopen
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit, urldefrag, urljoin
from xml.etree import ElementTree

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
EXTRACTOR_VERSION = 8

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
    transcript = """return Array.from(document.querySelectorAll('ytd-transcript-segment-renderer')).map(x=>({
      text: x.querySelector('.segment-text')?.innerText?.trim(),
      time: x.querySelector('.segment-timestamp')?.innerText?.trim()
    })).filter(x=>x.text && x.time)"""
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
        duration = browser.execute_script("return window.ytInitialPlayerResponse?.videoDetails?.lengthSeconds || document.querySelector('video')?.duration || 0")
        cues = [(timestamp(line['time']), line['text']) for line in lines]
        return transcript_blocks(cues, float(duration or 0))
    raise ExtractionError('no_transcript', 'Video page has no publicly visible transcript')


def timestamp(value):
    try:
        result = 0.0
        for part in value.strip().replace(',', '.').split(':'):
            result = result * 60 + float(part)
        return result
    except (ValueError, AttributeError):
        raise ExtractionError('no_transcript', 'Video captions have invalid timing')


def transcript_blocks(cues, duration):
    # Captions indicate actual speech; never substitute video descriptions.
    if not cues or not duration or not (0 < duration < 86400):
        raise ExtractionError('no_transcript', 'Video caption duration could not be verified')
    start, end = min(at for at, _ in cues), max(at for at, _ in cues)
    if start > min(90, duration * .15) or end < duration - max(45, min(120, duration * .15)):
        raise ExtractionError('no_transcript', 'Public captions do not cover the video duration')
    blocks, previous = [], None
    for _, text in sorted(cues):
        text = html.unescape(re.sub(r'<[^>]+>', '', text)).strip()
        if not text or text == previous or '♪' in text or '♫' in text:
            continue
        text = re.sub(r'^\s*\[(?:music|applause|laughter|instrumental)[^]]*\]\s*', '', text, flags=re.I)
        if text:
            blocks.append(('p', text))
            previous = text
    if sum(len(text.split()) for _, text in blocks) < min(20, max(4, duration / 5)):
        raise ExtractionError('no_transcript', 'Public captions contain insufficient spoken text')
    return blocks


def peertube_video(url):
    parsed = urlsplit(url)
    return bool(re.fullmatch(r'/(?:w|videos/watch)/[A-Za-z0-9-]+/?', parsed.path))


def public_response(url, limit=5_000_000):
    request = Request(url, headers={'User-Agent': 'Voxloom public content recovery'})
    with urlopen(request, timeout=30) as response:
        if urlsplit(response.geturl()).netloc != urlsplit(url).netloc:
            raise ExtractionError('incomplete_contents', 'Public source redirected outside the saved source host')
        body = response.read(limit + 1)
        if len(body) > limit:
            raise ExtractionError('incomplete_contents', 'Public source exceeds the bounded retrieval limit')
    return body


def peertube_transcript(url):
    parsed = urlsplit(url)
    origin = f'{parsed.scheme}://{parsed.netloc}'
    identifier = parsed.path.rstrip('/').rsplit('/', 1)[-1]
    try:
        info = json.loads(public_response(f'{origin}/api/v1/videos/{identifier}'))
        captions = json.loads(public_response(f'{origin}/api/v1/videos/{identifier}/captions'))['data']
        language = (info.get('language') or {}).get('id') or 'en'
        caption = next((item for item in captions if item.get('language', {}).get('id') == language), None)
        if not caption:
            raise ExtractionError('no_transcript', 'PeerTube has no public caption track for the video language')
        caption_url = urljoin(origin, caption['captionPath'])
        if urlsplit(caption_url).netloc != parsed.netloc:
            raise ExtractionError('no_transcript', 'PeerTube captions redirected outside the saved video host')
        vtt = public_response(caption_url).decode('utf-8-sig')
        cues = []
        for block in re.split(r'\n\s*\n', vtt.replace('\r\n', '\n')):
            lines = block.splitlines()
            for index, line in enumerate(lines):
                if '-->' in line:
                    start, end = line.split('-->', 1)
                    text = '\n'.join(lines[index+1:])
                    cues.append((timestamp(start), text))
                    cues.append((timestamp(end.strip().split()[0]), ''))
                    break
        return transcript_blocks(cues, float(info['duration']))
    except (HTTPError, URLError, ValueError, KeyError, TypeError) as error:
        if isinstance(error, ExtractionError):
            raise
        raise ExtractionError('no_transcript', 'PeerTube public transcript could not be verified') from error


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
    except WebDriverException:
        if github_repository_url(url):
            return github_readme(entry)
        raise
    switch_to_space(browser)
    try:
        if crawl and urlsplit(browser.current_url).hostname == 'mcp-explained.com' and urlsplit(browser.current_url).path.rstrip('/') == '':
            return render_mcp_lessons(browser, entry)
        if crawl and urlsplit(browser.current_url).hostname == 'sqlride.com' and urlsplit(browser.current_url).path.rstrip('/') in ('', '/learn'):
            return render_sqlride(browser, entry)
        if crawl and is_contents_url(browser.current_url):
            WebDriverWait(browser, 45).until(lambda driver: driver.execute_script(
                "return document.readyState !== 'loading' && document.querySelectorAll('a[href]').length > 0"
            ))
            return render_contents(browser, entry)
        try:
            return render_document(browser, entry)
        except ExtractionError as error:
            if github_repository_url(url) and error.kind in ('incomplete_repository', 'load_timeout', 'access_blocked', 'no_text'):
                return github_readme(entry)
            raise
    finally:
        browser.switch_to.default_content()


def requires_fresh_render(url):
    return True


def github_repository_url(url):
    parsed = urlsplit(url)
    return parsed.hostname == 'github.com' and bool(re.fullmatch(r'/[\w.-]+/[\w.-]+/?', parsed.path))


def is_contents_url(url):
    name = urlsplit(url).path.rstrip('/').rsplit('/', 1)[-1].lower()
    return name in {
        'toc', 'contents', 'table-of-contents', 'toc.html', 'contents.html'
    } or bool(re.fullmatch(r'.+[_-]index\.html?', name))


def github_readme(entry):
    """Retrieve the same repository's public README when Firefox cannot render it."""
    parsed = urlsplit(entry['url'])
    if not github_repository_url(entry['url']):
        raise ExtractionError('incomplete_repository', 'GitHub repository URL is not supported')
    endpoint = 'https://api.github.com/repos' + parsed.path.rstrip('/') + '/readme'
    request = Request(endpoint, headers={'Accept': 'application/vnd.github+json', 'User-Agent': 'Voxloom source recovery'})
    try:
        with urlopen(request, timeout=20) as response:
            raw = response.read(2_000_001)
        if len(raw) > 2_000_000:
            raise ExtractionError('incomplete_repository', 'GitHub README exceeds the recovery size limit')
        data = json.loads(raw)
        if data.get('encoding') != 'base64':
            raise ExtractionError('incomplete_repository', 'GitHub README has no inline content')
        text = base64.b64decode(data['content']).decode('utf-8')
    except HTTPError as error:
        kind = 'source_unavailable' if error.code == 404 else 'browser_error'
        raise ExtractionError(kind, f'GitHub public README returned HTTP {error.code}; source may be private, removed or temporarily unavailable') from error
    except (URLError, ValueError, KeyError, UnicodeError) as error:
        raise ExtractionError('incomplete_repository', 'GitHub public README could not be retrieved') from error
    if len(text.split()) < 8:
        raise ExtractionError('incomplete_repository', 'GitHub public README has insufficient content')
    title = html.escape(entry['title'])
    blocks = []
    code = False
    for line in text.splitlines():
        if line.strip().startswith('```'):
            blocks.append('</pre>' if code else '<pre>')
            code = not code
        elif code:
            blocks.append(html.escape(line) + '\n')
        elif line.strip():
            heading = re.match(r'^(#{1,6})\s+(.+)$', line)
            tag = f'h{len(heading[1])}' if heading else 'p'
            blocks.append(f'<{tag}>{html.escape(heading[2] if heading else line)}</{tag}>')
    if code:
        blocks.append('</pre>')
    provenance = html.escape(str(data.get('sha', '')), quote=True)
    return f'<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="voxloom-source-method" content="github-readme-api"><meta name="voxloom-source-revision" content="{provenance}"><title>{title}</title></head><body><h1>{title}</h1>{"".join(blocks)}</body></html>'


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
    series = re.match(r'(.+)[_-]index\.html?$', origin.path)
    for anchor in anchors:
        url = urldefrag(anchor['url']).url
        target = urlsplit(url)
        if (target.scheme, target.netloc) != (origin.scheme, origin.netloc):
            continue
        if not target.path.startswith(prefix) or target.path == origin.path or not anchor['title']:
            continue
        if target.path == prefix or is_contents_url(url) or target.path.endswith(('.pdf', '.zip', '.epub')):
            continue
        if series and not (re.fullmatch(re.escape(series[1]) + r'[-_]?\d+\.html?', target.path)
                           or re.match(r'^(part|chapter)\s+\d+\b', anchor['title'], re.I)):
            continue
        chapters.setdefault(url, anchor['title'])
    return render_chapters(browser, entry, origin, prefix, chapters)


def render_sqlride(browser, entry):
    # The published syllabus lists the canonical lesson URLs in course order.
    origin = urlsplit(browser.current_url)
    try:
        sitemap = ElementTree.fromstring(public_response('https://sqlride.com/sitemap.xml'))
    except (URLError, ElementTree.ParseError) as error:
        raise ExtractionError('incomplete_contents', 'SQLRide course sitemap unavailable') from error
    chapters = {}
    for location in sitemap.iter():
        if location.tag.rsplit('}', 1)[-1] == 'loc':
            url = (location.text or '').strip()
            parsed = urlsplit(url)
            if parsed.netloc == origin.netloc and parsed.scheme == origin.scheme and re.fullmatch(r'/learn/[^/]+/[^/]+/?', parsed.path):
                chapters[url] = parsed.path.rstrip('/').rsplit('/', 1)[-1].replace('-', ' ').title()
    return render_chapters(browser, entry, origin, '/learn/', chapters)


def render_mcp_lessons(browser, entry):
    """Read each actual visible lesson and its inspector steps."""
    WebDriverWait(browser, 30).until(lambda driver: driver.execute_script("return !!document.querySelector('#intro-start')"))
    browser.execute_script("const b=document.querySelector('#intro-start'); if(b.getClientRects().length) b.click()")
    lesson_ids = WebDriverWait(browser, 30).until(lambda driver: driver.execute_script("return Array.from(document.querySelectorAll('#list button[data-l]')).map(b=>b.dataset.l)"))
    if not lesson_ids or len(lesson_ids) > 60:
        raise ExtractionError('incomplete_contents', 'MCP lesson directory could not be enumerated')
    sections = []
    for lesson in lesson_ids:
        if not browser.execute_script("const b=Array.from(document.querySelectorAll('#list button[data-l]')).find(b=>b.dataset.l===arguments[0]); if(!b)return false; b.click();return true", lesson):
            raise ExtractionError('incomplete_contents', 'MCP lesson disappeared')
        info = browser.execute_script("return [document.querySelector('#ov-name')?.innerText,document.querySelector('#ov-sum')?.innerText,document.querySelector('#ov-more')?.innerText]")
        if not info[0] or not info[1]:
            raise ExtractionError('incomplete_contents', 'MCP lesson overview is unavailable')
        steps = browser.execute_script("return Array.from(document.querySelectorAll('#list button[data-step]')).map(b=>b.dataset.step)")
        if len(steps) > 80:
            raise ExtractionError('incomplete_contents', 'MCP lesson exceeds bounded step count')
        passages = [info[1], info[2]]
        for step in steps:
            text = browser.execute_script("""const b=Array.from(document.querySelectorAll('#list button[data-step]')).find(b=>b.dataset.step===arguments[0]); if(!b)return '';b.click();return document.querySelector('#insp')?.innerText || ''""", step)
            if not text.strip():
                raise ExtractionError('incomplete_contents', 'MCP lesson step did not render')
            if text not in passages:
                passages.append(text)
        title = html.escape(info[0])
        body = ''.join(f'<p>{html.escape(text)}</p>' for text in passages if text)
        sections.append(f'<section data-voxloom-chapter="{title}" data-source="{html.escape(entry["url"])}"><h1>{title}</h1>{body}</section>')
    title = html.escape(entry['title'])
    return f'<!doctype html><html lang="en"><head><meta charset="utf-8"><title>{title}</title></head><body>{"".join(sections)}</body></html>'


def render_chapters(browser, entry, origin, prefix, chapters):
    if not chapters or len(chapters) > 60:
        raise ExtractionError('incomplete_contents', 'Contents page has no bounded chapter list (maximum 60)')
    deadline = time.monotonic() + 3600
    maximum = int(os.getenv('VOXLOOM_MAX_TEXT_BYTES', '100000000'))
    sections = []
    total = 0
    chapter_cache = output / '.chapter-cache'
    chapter_cache.mkdir(exist_ok=True)
    for url, title in chapters.items():
        if time.monotonic() >= deadline:
            raise ExtractionError('incomplete_contents', 'Chapter crawl exceeded one hour')
        key = hashlib.sha256(json.dumps([EXTRACTOR_VERSION, entry['url'], entry.get('request_nonce'), url, title]).encode()).hexdigest()
        cached = chapter_cache / f'{key}.json'
        document = None
        if cached.is_file() and time.time() - cached.stat().st_mtime < 86400:
            document = load_json(cached, {}).get('document')
        restored = bool(document)
        if not document:
            document = render(browser, {'url': url, 'title': title}, crawl=False)
            final = urlsplit(browser.current_url)
            if (final.scheme, final.netloc) != (origin.scheme, origin.netloc) or not final.path.startswith(prefix):
                raise ExtractionError('incomplete_contents', 'Chapter redirected outside the work')
        body = document.split('<body>', 1)[1].split('</body>', 1)[0]
        if len(body.split()) < 80 or 'only available in the' in body.lower():
            raise ExtractionError('incomplete_contents', f'Chapter unavailable or insufficient text: {title}')
        if not restored:
            atomic_json(cached, {'document': document})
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
    github_repository = github_repository_url(url)
    if github_repository and not github_repository_url(browser.current_url):
        raise ExtractionError('incomplete_repository', 'GitHub redirected away from the repository')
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
    is_peertube = peertube_video(browser.current_url) and (current.hostname == 'tube.kockatoo.org' or browser.execute_script("return !!document.querySelector('my-video-watch, my-video-player, meta[name=generator][content*=PeerTube]')"))
    blocks = peertube_transcript(browser.current_url) if is_peertube else visible_transcript(browser)
    if blocks is None:
        blocks = browser.execute_script(EXTRACT)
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
    text = ' '.join(substantive)
    if re.search(r'\b(member-only story|this story is for members only|subscribe to continue reading|unlock this article)\b', text, re.I):
        # With a membership marker, absence of verified full access must not
        # turn an excerpt into a finished audiobook.
        raise ExtractionError('access_blocked', 'Article is marked as restricted or member-only; supply the complete text')
    return f'<!doctype html><html lang="en"><head><meta charset="utf-8"><title>{html.escape(title)}</title></head><body><h1>{html.escape(title)}</h1>{"".join(rendered)}</body></html>'


def main():
    for cached in (output / '.chapter-cache').glob('*.json'):
        if time.time() - cached.stat().st_mtime >= 86400:
            cached.unlink(missing_ok=True)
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
        if old.get("extractor_version") == EXTRACTOR_VERSION and old.get('url') == entry['url'] and old.get('title') == entry['title'] and (output / entry["file"]).is_file() and not (retry and (request.get('action') == 'refresh' or str(entry['id']) in failures)):
            manifest[entry["id"]] = {**entry, 'render_hash': content_hash(output / entry['file']), 'request_nonce': old.get('request_nonce'), 'render_method': old.get('render_method', 'firefox')}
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
                entry['request_nonce'] = nonce
                content = render(browser, entry)
                path = output / entry["file"]
                temporary = path.with_suffix(".html.partial")
                temporary.write_text(content, encoding="utf-8")
                temporary.replace(path)
                method = 'github-readme-api' if 'name="voxloom-source-method" content="github-readme-api"' in content else 'firefox'
                manifest[entry["id"]] = {**entry, 'render_hash': content_hash(path), 'request_nonce': nonce, 'render_method': method}
                failures.pop(key, None)
                atomic_json(output / "manifest.json", list(manifest.values()))
                print(f"Rendered Linkding bookmark {key} ({len(manifest)}/{len(bookmarks)} ready)", flush=True)
            except (WebDriverException, ValueError, OSError) as error:
                attempt = (failure.get('attempts', 0) if failure.get('url') == entry['url'] and not fresh_request else 0) + 1
                reason = getattr(error, 'msg', None) or str(error).strip() or type(error).__name__
                at = time.time()
                kind = getattr(error, 'kind', 'browser_error')
                delay = RETRY_SECONDS if kind == 'source_unavailable' else min(RETRY_SECONDS, 300 * 3 ** min(attempt - 1, 4))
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
