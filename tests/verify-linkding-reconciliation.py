"""Offline checks for revision reconciliation and crash-safe scoped ownership."""
import importlib.util
import json
import os
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('importer', ROOT / 'tools/import-linkding-epubs.py')
importer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(importer)


with tempfile.TemporaryDirectory() as temporary:
    directory = Path(temporary)
    os.environ.update(VOXLOOM_LINKDING_EXPORT=temporary, BOOKORBIT_URL='http://fixture', BOOKORBIT_LIBRARY_ID='1', CREDENTIALS_DIRECTORY=temporary)
    (directory/'bookorbit-key').write_text('fixture')
    bookmark = {'id':2,'title':'Article','url':'https://example.org/original','file':'2.html'}
    (directory/'2.html').write_text('<html><body><h1>Article</h1><p>The original article has meaningful text.</p></body></html>')
    def write(name, value):
        (directory/name).write_text(json.dumps(value))
    write('bookmarks.json',[bookmark])
    write('manifest.json',[bookmark])
    (directory/'epubs').mkdir()
    importer.write_epub(bookmark,directory/'2.html',directory/'epubs/Linkding-2.epub')
    write('bookorbit-imports.json',[{'id':2,'book_id':7,'library_id':1,'title':bookmark['title'],'url':bookmark['url']}])
    records = {7:{'id':7,'title':'Article','description':'Voxloom Linkding bookmark 2. Original URL: https://example.org/original','files':[{'format':'epub'}]}}
    class FakeOrbit:
        library = 1
        def __init__(self,*args): pass
        def catalogue(self): return list(records.values())
        def detail(self,id): return records.get(id)
        def upload(self,path): raise AssertionError('Existing imports must be reconciled, not blindly reuploaded')
    importer.BookOrbit = FakeOrbit
    importer.main()
    current = json.loads((directory/'bookorbit-imports.json').read_text())[0]
    assert current['book_id']==7 and len(current['revision'])==64
    updated = {**bookmark,'url':'https://example.org/updated'}
    write('bookmarks.json',[updated])
    importer.main()
    assert not (directory/'replacements/2.json').exists(), 'Do not replace until a new page is rendered'
    write('manifest.json',[updated])
    (directory/'2.html').write_text('<html><body><h1>Article</h1><p>The changed article is now ready for import.</p></body></html>')
    importer.main()
    request = json.loads((directory/'replacements/2.json').read_text())
    assert request['state']=='queued' and request['previous']['book_id']==7
    assert (directory/'epubs'/request['file']).is_file()
    assert json.loads((directory/'bookorbit-imports.json').read_text())[0]['book_id']==7
    write('bookmarks.json',[])
    write('manifest.json',[])
    importer.main()
    assert json.loads((directory/'import-status.json').read_text())['2']['state']=='removed'
    assert json.loads((directory/'bookorbit-imports.json').read_text())[0]['book_id']==7
    write('bookmarks.json',[bookmark])
    write('manifest.json',[bookmark])
    (directory/'2.html').write_text('<html><body><h1>Article</h1><p>The original article has meaningful text.</p></body></html>')
    (directory/'replacements/2.json').unlink()
    records.clear()
    importer.main()
    request = json.loads((directory/'replacements/2.json').read_text())
    assert request['state']=='queued' and request['revision']==current['revision']
    print('Verified legacy adoption, changed-URL staging, missing EPUB repair, and retaining removed bookmarks.')

with tempfile.TemporaryDirectory() as temporary:
    directory = Path(temporary)
    os.environ.update(VOXLOOM_LINKDING_EXPORT=temporary, CREDENTIALS_DIRECTORY=temporary)
    (directory/'bookorbit-key').write_text('fixture')
    bookmark = {'id':3,'title':'Delayed metadata','url':'https://example.org/delayed','file':'3.html'}
    (directory/'3.html').write_text('<html><body><p>Content accepted for import.</p></body></html>')
    (directory/'bookmarks.json').write_text(json.dumps([bookmark]))
    (directory/'manifest.json').write_text(json.dumps([bookmark]))
    uploads = []
    detail = {'id':9,'files':[{'format':'epub'}], 'description':None}
    class PendingOrbit:
        library = 1
        def __init__(self,*args): pass
        def catalogue(self): return [detail] if uploads else []
        def detail(self,id): return detail if id == 9 else None
        def recover(self,*args): return None
        def upload(self,path): uploads.append(path); return 9
    importer.BookOrbit = PendingOrbit
    importer.main()
    status = json.loads((directory/'import-status.json').read_text())['3']
    assert status['state'] == 'verifying' and status['pending_book_id'] == 9
    importer.main()
    assert len(uploads) == 1, 'A pending upload must never be duplicated'
    detail['description'] = f'Voxloom Linkding bookmark 3. Original URL: {bookmark["url"]}. Revision: {status["revision"]}.'
    importer.main()
    assert json.loads((directory/'bookorbit-imports.json').read_text())[0]['book_id'] == 9
    assert len(uploads) == 1
    print('Verified delayed metadata is a pending import, and accepted EPUBs are not duplicated.')
