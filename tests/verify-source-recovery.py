"""Offline regression checks for public README recovery and partial chapter retries."""
import base64
import importlib.util
import io
import json
import os
import tempfile
from pathlib import Path
from unittest.mock import patch
from urllib.error import HTTPError

ROOT = Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {'VOXLOOM_LINKDING_EXPORT': directory}):
    spec = importlib.util.spec_from_file_location('renderer', ROOT / 'tools/scrape-linkding-content.py')
    renderer = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(renderer)
    entry = {'url': 'https://github.com/rkaehn/uniform', 'title': 'Uniform'}
    readme = {'encoding': 'base64', 'content': base64.b64encode(b'# Uniform\nA UI toolkit with example documentation and substantive source material.').decode(), 'sha': 'fixture'}
    with patch.object(renderer, 'urlopen', return_value=io.BytesIO(json.dumps(readme).encode())) as request:
        html = renderer.github_readme(entry)
        assert 'github-readme-api' in html and 'substantive source material' in html
        assert request.call_args.args[0].full_url == 'https://api.github.com/repos/rkaehn/uniform/readme'
    with patch.object(renderer, 'urlopen', side_effect=HTTPError(entry['url'], 404, 'Not found', {}, None)):
        try:
            renderer.github_readme(entry)
            raise AssertionError('Unavailable repositories must not generate synthetic content')
        except renderer.ExtractionError as error:
            assert error.kind == 'source_unavailable'

    class Browser:
        current_url = 'https://example.org/book/toc'
        def execute_script(self, script):
            return [{'url': 'https://example.org/book/chapter1', 'title': 'One'},
                    {'url': 'https://example.org/book/chapter2', 'title': 'Two'}]

    browser = Browser()
    toc = {'url': browser.current_url, 'title': 'Book'}
    calls = []
    def fetch(browser, entry, crawl=False):
        calls.append(entry['url'])
        browser.current_url = entry['url']
        if entry['url'].endswith('chapter2') and calls.count(entry['url']) == 1:
            raise renderer.ExtractionError('load_timeout', 'Chapter temporarily unavailable')
        return '<html><body><p>' + 'substantive text ' * 60 + '</p></body></html>'

    with patch.object(renderer, 'render', side_effect=fetch):
        try:
            renderer.render_contents(browser, toc)
            raise AssertionError('Incomplete work must be held')
        except renderer.ExtractionError:
            pass
        browser.current_url = toc['url']
        result = renderer.render_contents(browser, toc)
        assert calls.count('https://example.org/book/chapter1') == 1
        assert calls.count('https://example.org/book/chapter2') == 2
        assert result.count('data-voxloom-chapter=') == 2
    cues = [(0, 'The complete public source begins here with spoken words.'), (30, '[Music]'), (60, 'The middle of the source is present with spoken words.'), (110, 'The final public caption is available here.'), (120, '')]
    assert len(renderer.transcript_blocks(cues, 120)) == 3
    try:
        renderer.transcript_blocks(cues[:2], 120)
        raise AssertionError('Incomplete video captions must be held')
    except renderer.ExtractionError as error:
        assert error.kind == 'no_transcript'

print('Verified public README fallback, unavailable repository hold and resumable complete chapter crawl.')
