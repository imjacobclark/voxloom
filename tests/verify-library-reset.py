"""Regression checks for explicit and restartable library cleanup."""
import importlib.util
import json
import sqlite3
import tempfile
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('reset', ROOT / 'tools/reset-library.py')
reset = importlib.util.module_from_spec(spec)
spec.loader.exec_module(reset)


class FakeNotebook:
    def __init__(self):
        self.sources = {'notebook:a': ['source:generated', 'source:shared', 'source:manual'], 'notebook:b': ['source:shared']}
        self.notes = {'note:generated', 'note:manual'}

    def request(self, path, method='GET', body=None, headers=None):
        if path == '/notebooks':
            return [{'id':'notebook:a','name':'Example','voxloom_identity':'Voxloom ebook bookorbit:1:7'}, {'id':'notebook:b','name':'Manual'}]
        if path.startswith('/sources?'):
            notebook = parse_qs(urlsplit(path).query)['notebook_id'][0]
            return [{'id': source, 'title': 'Example'} for source in self.sources[notebook]]
        if path.startswith('/notes?'):
            return [{'id':note, 'title':'Voxloom chapter 1 — Example [123456789abc]' if note == 'note:generated' else 'Manual', 'note_type':'ai' if note == 'note:generated' else 'human'} for note in self.notes]
        raise AssertionError(path)


with tempfile.TemporaryDirectory() as directory:
    state = Path(directory)
    with sqlite3.connect(state / 'voxloom.db') as db:
        db.execute('CREATE TABLE books (source TEXT, external_id TEXT, title TEXT)')
        db.execute('INSERT INTO books VALUES (?,?,?)', ('bookorbit','1:7','Example'))
        cache = state / 'notebook-links'
        cache.mkdir()
        (cache / 'link.json').write_text(json.dumps({'notebook_id':'notebook:a', 'source_id':'source:generated', 'external_source_ids':['source:shared'], 'research_note_ids':['note:generated']}))
        inventory = reset.notebook_inventory(FakeNotebook(), db, state)
        assert inventory == {'sources':['source:generated'], 'detach':[['notebook:a','source:shared']], 'notes':['note:generated']}, inventory

    archive = state / 'reset'
    archive.mkdir()
    path = archive / 'inventory.json'
    reset.save(path, inventory)
    assert json.loads(path.read_text()) == inventory
    assert not path.with_suffix('.partial').exists()
    assert (state / 'notebook-links/link.json').exists()
    traces = state / '.pipeline-traces'
    (traces / 'job').mkdir(parents=True)
    (traces / 'job' / 'trace.json').write_text('{}')
    (state / 'pastes').mkdir()
    (state / 'pastes' / 'original.json').write_text('{"text":"original"}')
    reset.clear_pipeline_traces(state)
    assert traces.is_dir() and not list(traces.iterdir())
    assert (state / 'pastes' / 'original.json').is_file()

print('Verified generated source ownership, shared-source detachment and persistent cleanup inventory.')
