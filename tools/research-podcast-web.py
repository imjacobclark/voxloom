"""Retrieve independent public sources through the same headed Firefox renderer as Linkding."""
import importlib.util
from datetime import datetime, timezone
from html.parser import HTMLParser
import ipaddress
import json
import os
from pathlib import Path
import re
import socket
import sys
import time
from urllib.parse import parse_qs, urlencode, urlsplit, urlunsplit

from selenium.webdriver.support.ui import WebDriverWait
from selenium.common.exceptions import WebDriverException

request_path, work = map(Path, sys.argv[1:3])
request = json.loads(request_path.read_text())
work.mkdir(parents=True, exist_ok=True)
(work / "browser").mkdir(exist_ok=True)
os.environ["VOXLOOM_LINKDING_EXPORT"] = str(work / "browser")
spec = importlib.util.spec_from_file_location("renderer", Path(os.environ.get("VOXLOOM_RENDERER", str(Path(__file__).with_name("scrape-linkding-content.py")))))
renderer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(renderer)

STOPWORDS = set("the a an and or of to is in on with from for this that how what why when through about".split())


class ReadableText(HTMLParser):
    def __init__(self):
        super().__init__()
        self.parts = []
        self.body = False

    def handle_starttag(self, tag, attrs):
        if tag == "body":
            self.body = True
        elif self.body and tag in ("p", "pre", "h1", "h2", "h3", "h4", "h5", "h6"):
            self.parts.append("\n\n")

    def handle_endtag(self, tag):
        if tag == "body":
            self.body = False

    def handle_data(self, data):
        if self.body:
            self.parts.append(data)


def public_url(raw):
    """Search results may contain tracking redirects or private network URLs."""
    parsed = urlsplit(raw)
    if parsed.netloc.endswith("duckduckgo.com") and parsed.path.startswith("/l/"):
        raw = parse_qs(parsed.query).get("uddg", [""])[0]
        parsed = urlsplit(raw)
    host = parsed.hostname
    if parsed.scheme not in ("http", "https") or not host or parsed.username or parsed.password:
        return None
    if any(host == domain or host.endswith("." + domain) for domain in ("duckduckgo.com", "google.com", "bing.com", "localhost", "xwarp.uk")):
        return None
    try:
        addresses = socket.getaddrinfo(host, None)
        if not addresses or any(not ipaddress.ip_address(item[4][0]).is_global for item in addresses):
            return None
    except (OSError, ValueError):
        return None
    return urlunsplit((parsed.scheme, parsed.netloc, parsed.path, parsed.query, ""))


def terms(text):
    return {word for word in re.findall(r"[\w-]+", text.casefold()) if len(word) >= 3 and word not in STOPWORDS}


def substantive_evidence(content, topic_terms, repository=None):
    paragraphs = [part.strip() for part in content.split('\n\n') if len(part.split()) >= 20]
    if repository:
        owner, name = repository.casefold().split('/', 1)
        relevant = [part for part in paragraphs if re.search(r'(?<![\w-])(?:' + re.escape(owner) + '|' + re.escape(name) + r')(?![\w-])', part.casefold())]
        return sum(len(part.split()) for part in relevant) >= 80
    relevant = [part for part in paragraphs if len(topic_terms & terms(part)) >= min(2, len(topic_terms))]
    return sum(len(part.split()) for part in relevant) >= 60


def shingles(text):
    tokens = re.findall(r'\w+', text.casefold())
    return set(zip(tokens, tokens[1:], tokens[2:], tokens[3:], tokens[4:]))


def duplicates(content, found):
    candidate = shingles(content[:60000])
    for article in found:
        previous = shingles(article['text'])
        if candidate and previous and len(candidate & previous) / min(len(candidate), len(previous)) >= 0.65:
            return True
    return False


def search(browser, query):
    browser.get("https://html.duckduckgo.com/html/?" + urlencode({"q": query}))
    try:
        WebDriverWait(browser, 15).until(lambda driver: driver.execute_script("return document.querySelectorAll('a.result__a').length > 0"))
    except WebDriverException:
        if not browser.execute_script("return Boolean(document.querySelector('.no-results'))"):
            raise RuntimeError("Search results did not render")
        return []
    return browser.execute_script("return Array.from(document.querySelectorAll('a.result__a')).slice(0, 10).map(a => ({title:a.innerText, url:a.href}))")


def main():
    title = " ".join(request["title"].split())[:230]
    author = ", ".join(a for a in request.get("authors", []) if not re.fullmatch(r"[\w.-]+\.[a-z]{2,}", a, re.I))[:100]
    # Send bibliographic metadata to the search engine, never private chapter text.
    topic = f"{title} {author}".strip()
    repository_match = re.match(r'^GitHub\s*-\s*([\w.-]+/[\w.-]+)', title, re.I)
    repository = repository_match.group(1) if repository_match else None
    if request.get('queries'):
        queries = request['queries']
    elif repository:
        queries = [f'"{repository}" documentation developer examples', f'"{repository}" discussion limitations accessibility criticism']
    elif request.get("format") == "fiction":
        queries = [topic + " author interview literary analysis", topic + " independent reviews interpretation historical context"]
    else:
        queries = [topic + " authoritative evidence primary sources independent analysis",
                   topic + " criticism counterarguments limitations evidence"]
    found = []
    search_log = []
    domains = {a.lower() for a in request.get("authors", []) if re.fullmatch(r"[\w.-]+\.[a-z]{2,}", a, re.I)}
    seen = set()
    deadline = time.monotonic() + 480
    for attempt in range(3):
        try:
            browser = renderer.start_browser()
            break
        except WebDriverException as exc:
            print(f"Firefox startup attempt {attempt + 1} failed: {exc.msg}", file=sys.stderr, flush=True)
            if attempt == 2:
                raise
            # A failed launch can leave a locked profile. The research profile
            # is private scratch, so use a new one for the next attempt.
            renderer.profile = work / 'browser' / f'.firefox-profile-retry-{attempt + 1}'
            renderer.profile.mkdir(mode=0o700, exist_ok=True)
            time.sleep(3)
    try:
        for query in queries:
            try:
                results = search(browser, query)
            except (WebDriverException, RuntimeError):
                search_log.append({'query':query,'state':'failed','results':[]})
                (work / 'search-log.json').write_text(json.dumps(search_log, ensure_ascii=False))
                continue
            search_log.append({'query':query,'state':'completed','results':results})
            (work / 'search-log.json').write_text(json.dumps(search_log, ensure_ascii=False))
            added = 0
            for result in results:
                if added >= 2 or len(found) >= 4 or time.monotonic() >= deadline:
                    break
                url = public_url(result.get("url", ""))
                if not url or url in seen:
                    continue
                seen.add(url)
                domain = urlsplit(url).hostname
                if domain in domains:
                    continue
                try:
                    rendered = renderer.render(browser, {"url": url, "title": result["title"]})
                    final_url = public_url(browser.current_url)
                    if not final_url or urlsplit(final_url).hostname in domains:
                        continue
                    parser = ReadableText()
                    parser.feed(rendered)
                    content = "".join(parser.parts).strip()
                    keywords = terms(query if request.get('queries') else title)
                    if keywords and not (keywords & terms(result["title"] + " " + content[:12000])):
                        continue
                    if len(content) < 350 or not substantive_evidence(content, keywords, repository) or duplicates(content, found):
                        continue
                    found.append({
                        "url": final_url, "title": " ".join((browser.title or result["title"]).split())[:240],
                        "text": content[:60000], "retrieved_at": datetime.now(timezone.utc).isoformat(),
                        "query": query,
                    })
                    domains.add(urlsplit(final_url).hostname)
                    added += 1
                    (work / "sources-in-progress.json").write_text(json.dumps(found, ensure_ascii=False), encoding="utf-8")
                except (WebDriverException, ValueError, OSError):
                    continue
    finally:
        browser.quit()
    if not any(item["state"] == "completed" for item in search_log):
        raise RuntimeError("All independent evidence searches failed")
    partial = work / "sources.json.partial"
    partial.write_text(json.dumps(found, ensure_ascii=False), encoding="utf-8")
    partial.replace(work / "sources.json")
    print(f"Retrieved {len(found)} independent web sources", flush=True)


if __name__ == "__main__":
    main()
