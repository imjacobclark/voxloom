"""Focused offline checks for native production helpers."""
import importlib.util
import asyncio
import base64
import io
import json
import subprocess
import shutil
import sys
import tempfile
import time
import wave
from pathlib import Path
from types import SimpleNamespace
from zipfile import ZipFile
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, file)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


extractor = load('chapter_extractor', ROOT / 'tools/extract-epub-chapters.py')
dialogue = load('dialogue', ROOT / 'tools/voxloom-notebook-dialogue.py')
fish = load('fish', ROOT / 'nix/voxloom-nixos/speech/fish-proxy.py')
narration = load('narration', ROOT / 'tools/narration-direction.py')
mastering = load('mastering', ROOT / 'tools/audio_mastering.py')
paste = load('paste', ROOT / 'tools/paste-epub.py')
native_trace = load('native_trace', ROOT / 'tools/voxloom-pipeline-trace.py')

with tempfile.TemporaryDirectory() as directory:
    import os
    import uuid
    from xml.etree import ElementTree as ET
    root = Path(directory)
    epub = root / 'pasted.epub'
    paste.write_epub({'id':'a'*64, 'title':'<Example>', 'text':'First & second\n\n<literal markup>', 'author':None}, epub)
    with ZipFile(epub) as archive:
        assert archive.read('mimetype') == b'application/epub+zip'
        body = ET.fromstring(archive.read('content.xhtml'))
        assert 'First & second' in ''.join(body.itertext()) and '<literal markup>' in ''.join(body.itertext())
        assert b'Voxloom pasted text' in archive.read('book.opf')
    job = str(uuid.uuid4())
    (root/job).mkdir()
    with patch.dict(os.environ, {'VOXLOOM_TRACE_DIR': str(root)}):
        step = native_trace.TraceStep(job, 'Research transformation', 'ollama/qwen', prompt=[{'role':'user','content':'fixture'}])
        step.finish('Actual output')
        assert len(list((root/job).glob('*.json'))) == 1
        record = json.loads(next((root/job).glob('*.json')).read_text())
        assert record['status'] == 'completed' and record['output'] == 'Actual output' and record['prompt'][0]['content'] == 'fixture'
        assert native_trace.TraceStep('../outside','invalid').path is None
        with native_trace.production_context({'trace_job':job,'format':'brief'}):
            assert native_trace.job_from_episode(str(uuid.uuid4())) == job
            native_trace.speech_progress(job, 2, 4, 'verifying')
            assert json.loads((root/job/'speech-progress').read_text())['percent'] == 50
        assert native_trace.job_from_episode(str(uuid.uuid4())) is None

with tempfile.TemporaryDirectory() as directory:
    book = Path(directory) / 'fixture.epub'
    with ZipFile(book, 'w') as archive:
        archive.writestr('META-INF/container.xml', '<container><rootfiles><rootfile full-path="EPUB/book.opf"/></rootfiles></container>')
        archive.writestr('EPUB/book.opf', '<package><metadata><title>Fixture</title><creator>Author</creator></metadata><manifest><item id="nav" href="nav.xhtml" properties="nav"/><item id="body" href="body.xhtml"/><item id="extra" href="continuation.xhtml"/></manifest><spine><itemref idref="nav"/><itemref idref="body"/><itemref idref="extra"/></spine></package>')
        archive.writestr('EPUB/nav.xhtml', '<html xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol><li><a href="body.xhtml#first">One</a><ol><li><a href="body.xhtml#section">Section</a></li></ol></li><li><a href="body.xhtml#second">Two</a></li></ol></nav></body></html>')
        archive.writestr('EPUB/body.xhtml', '<html><body><h1 id="first">One</h1><p>First passage.</p><h2 id="section">Section</h2><p>Nested passage.</p><h1 id="second">Two</h1><p>Second passage.</p></body></html>')
        archive.writestr('EPUB/continuation.xhtml', '<html><body><p>Continued final chapter.</p></body></html>')
    chapters, meta = extractor.extract(book)
    assert len(chapters) == 2, chapters
    assert 'Nested passage' in chapters[0][2]
    assert 'Continued final chapter' in chapters[1][2]
    normalized = Path(directory) / 'narration.epub'
    extractor.narration_epub(normalized, chapters, meta)
    reextracted, _ = extractor.extract(normalized)
    assert [chapter[2] for chapter in reextracted] == [chapter[2] for chapter in chapters]

turns = [SimpleNamespace(speaker='Alex', dialogue='[thoughtfully] A test.'), SimpleNamespace(speaker='Jamie', dialogue='[invented direction] Another test.')]
assert sum(dialogue.segment_word_limit('brief',3,i) for i in range(3)) <= 650
assert dialogue.spoken_words(turns) == 4
soft, hard = dialogue.episode_segment_budget('brief', 3, 0, 1, 334, 0)
assert soft <= hard and hard >= 111
_, final = dialogue.episode_segment_budget('brief', 3, 2, 1, 334, 220)
assert final == 114
for total in (300, 334, 650):
    used = 0
    for index in range(3):
        target, limit = dialogue.episode_segment_budget('brief', 3, index, 'standard', total, used)
        assert 100 <= target <= limit
        used += limit
    assert used <= total
catalog = dialogue.evidence_catalog({'voxloom_primary_evidence': [{'source_id':'source:1','title':'Primary','content':'The system’s original evidence is available.'}]}, 'unrelated terms')
assert catalog['P001']['source_id'] == 'source:1'
resolved, invalid = dialogue.resolve_evidence([{'passage_id':'P001', 'claim':'A claim'}, {'excerpt':"The system's original evidence"}], catalog)
assert len(resolved) == 2 and not invalid
quality = load('audiobook_quality', ROOT / 'tools/audiobook-production.py')
assert quality.words('T H E 42%') == quality.words('THE forty two percent')
assert quality.words('Handout19, 3.8 MB, 2026.') == quality.words('Handout nineteen, three point eight M B, twenty twenty-six.')
assert quality.words('35275') == quality.words('thirty-five thousand, two hundred and seventy-five')
assert quality.words('2026') == quality.words('two thousand and twenty-six')
assert quality.words('et al. x = 2 × 3') == quality.words('and others. x equals two times three')
assert quality.words('arXiv:2607.00533') != quality.words('arXiv:2607.533')
expected_words = [f'word{i}' for i in range(100)]
assert quality.alignment(expected_words, expected_words)['coverage'] == 1
shortened = quality.alignment(expected_words, expected_words[:40]+expected_words[60:])
assert shortened['coverage'] == .8 and shortened['largest_omission'] == 20
with tempfile.TemporaryDirectory() as directory:
    root = Path(directory)
    job = str(uuid.uuid4())
    (root/job).mkdir()
    payloads = []
    def fake_render(url, key, payload, target):
        payloads.append(payload)
        target.write_bytes(b'fixture' * 200)
    with patch.dict(sys.modules, {'open_notebook.voxloom_pipeline_trace': native_trace}), patch.dict(os.environ, {'VOXLOOM_TRACE_DIR': str(root), 'VOXLOOM_TURBO_TTS_URL':'http://fixture/v1', 'VOXLOOM_VERIFY_AUDIO':'1'}), patch.object(dialogue, 'render_one', side_effect=fake_render), patch.object(dialogue, 'verify', return_value={'passed': True}) as verify_mock:
        with native_trace.production_context({'trace_job':job,'format':'brief','source_revision':'fixture'}):
            asyncio.run(dialogue.render_dialogue(turns, {'Alex':'af_heart','Jamie':'am_michael'}, {}, root/'episode', str(uuid.uuid4()), turbo=True))
            asyncio.run(dialogue.render_dialogue(turns, {'Alex':'af_heart','Jamie':'am_michael'}, {}, root/'retry', str(uuid.uuid4()), turbo=True))
        assert len(payloads) == verify_mock.call_count == 1
        assert json.loads((root/'retry'/'quality.json').read_text())[0]['checkpoint_restored']
    assert all(payload['voxloom_job'] == job for payload in payloads)
    progress = json.loads((root/job/'speech-progress').read_text())
    assert progress['completed'] == progress['total'] == len(payloads) and progress['percent'] == 100
    assert progress['phase'] == 'completed'
groups = list(dialogue.batches(turns, {'Alex':'af_heart', 'Jamie':'am_michael'}))
assert len(groups) == 1 and 'invented direction' not in groups[0][1]
assert '<|speaker:1|>' in groups[0][1]
assert dialogue.clean_direction('[genuinely surprised] Really?') == '[genuinely surprised] Really?'
marked = [turns[0], SimpleNamespace(speaker='Jamie', dialogue=dialogue.TRANSITION_MARKER + ' [with quiet conviction] Another test.')]
segments = list(dialogue.batches(marked, {'Alex':'studio_host_a', 'Jamie':'studio_host_b'}))
assert len(segments) == 2 and segments[1][2] and dialogue.TRANSITION_MARKER not in segments[1][1]
original = ['How does this work?', 'Consider a small example.', 'The explanation follows.']
assert ' '.join(narration.group_passages(original, 45)) == ' '.join(original)
assert narration.direct_narration(original[0]) == '[curiously] ' + original[0]
assert narration.direct_narration(original[1]) == '[slows down to explain] ' + original[1]
assert narration.direct_narration(original[2]) == original[2]
assert fish.MAX_GPU_TEXT_BYTES >= 400
text = '<|speaker:0|>' + 'First sentence. ' * 15 + '<|speaker:1|>' + 'Second sentence. ' * 15
first, second = fish.split_input(text)
assert first.startswith('<|speaker:0|>') and second.startswith('<|speaker:1|>')
context = json.dumps({'voxloom_chapter_research': [{'title': f'Chapter {i}', 'content': f'Unique evidence {i}'} for i in range(10)]})
segments = '\n'.join(dialogue.chapter_context(context, 7, i) for i in range(1, 6))
assert all(segments.count(f'Unique evidence {i}') == 1 for i in range(10))
print('Verified shared chapter order, nested navigation, canonical EPUB and native multi-speaker chunking.')

balanced = json.dumps({
    "voxloom_chapter_research": [{"title":"A claim","content":"The study measures memory performance and throughput."}],
    "voxloom_external_evidence": [
        {"title":"Independent experiment","content":"Original URL: https://example.org/replication\n\nThe first paragraph is background.\n\nThe memory performance and throughput findings differ in the independent experiment."},
        {"title":"Unrelated subject","content":"Original URL: https://example.org/other\n\nVolcanic geology and ocean sediments."},
    ],
})
section = dialogue.chapter_context(balanced, 3, 1)
assert "The study measures memory performance" in section
assert "https://example.org/replication" in section and "findings differ" in section
assert "Unrelated subject" not in section
assert "Independent web evidence" in dialogue.chapter_context(balanced, 3)
print("Verified independent evidence remains distinct from primary chapter order and relevant passages retain provenance.")

# The prior 350-character overview cut assertions off mid-sentence, leading
# the audit to reject correct descriptions of authentication and architecture.
primary = 'Authentication uses SSH keys. No separate password is required. The architecture runs Linux in WebAssembly.'
context = json.dumps({
    'voxloom_chapter_research': [{'title':'Computer service', 'note_id':'note:fixture', 'content':'Background. ' * 35 + 'Authentication uses SSH keys. The architecture runs Linux in WebAssembly.'}],
    'voxloom_primary_evidence': [{'title':'Original service documentation','source_id':'source:primary','content':primary}],
    'voxloom_external_evidence': [{'title':'Secondary report','source_id':'source:secondary','content':'The service uses a remote shell.'}],
})
overview = dialogue.chapter_context(context, 3, 0)
assert 'The architecture runs Linux in WebAssembly.' in overview
assert 'source:primary' in overview and 'Authentication uses SSH keys.' in overview
advice = {'severity':'advisory','turn':0,'instruction':'Consider a shorter introduction'}
evidence = {'claim':'SSH keys authenticate','source_id':'source:primary','excerpt':'Authentication uses SSH keys.'}
assert dialogue.audit_issues({'passed':False,'issues':[advice],'evidence':[evidence]}, overview, 2) == ([], [advice])
# Unsupported superlatives and a contradictory series count remain blocking.
for instruction in ['The evidence does not establish that beginners struggle most.', 'The author gives five chapters, not six.']:
    issue = {'severity':'material','turn':1,'instruction':instruction}
    assert dialogue.audit_issues({'passed':False,'issues':[issue],'evidence':[evidence]}, overview, 2)[0] == [issue]
wrong_reference = {**evidence, 'source_id':'source:secondary'}
assert dialogue.audit_issues({'passed':True,'issues':[],'evidence':[wrong_reference]}, overview, 2)[0]
assert dialogue.segment_word_limit('deep_dive', 3, 1, maximum=500) == 275
with tempfile.TemporaryDirectory() as directory:
    job = str(uuid.uuid4())
    (Path(directory)/job).mkdir()
    with patch.dict(os.environ, {'VOXLOOM_TRACE_DIR':directory}):
        production = {'source_revision':'a','generation_mode':'local'}
        saved = dialogue.checkpoint_file(job, production, 'segment', 'outline')
        dialogue.save_checkpoint(saved, '{"approved":true}')
        assert dialogue.load_checkpoint(saved, json.loads) == {'approved':True}
        assert dialogue.checkpoint_file(job, {**production,'source_revision':'b'}, 'segment', 'outline') != saved
        assert dialogue.checkpoint_file(job, {**production,'generation_mode':'turbo'}, 'segment', 'outline') != saved
print('Verified complete primary evidence, advisory vs material audit issues, source attribution and revision-keyed recovery.')

pcm = b'\x01\x00' * 16000
def verify_request(request, timeout):
    data = base64.b64decode(json.loads(request.data)['audio'])
    with wave.open(io.BytesIO(data), 'rb') as audio:
        assert audio.getnframes() == 16000
        assert audio.getframerate() == 16000
        assert audio.readframes(16000) == pcm
    return io.BytesIO(b'{"text":"A test"}')

with patch.object(dialogue.subprocess, 'run', return_value=SimpleNamespace(stdout=pcm)), patch.object(dialogue.urllib.request, 'urlopen', side_effect=verify_request):
    assert dialogue.verify('http://localhost/v1/audio/speech', None, 'A test', Path('test.mp3'))['passed']

samples = io.BytesIO()
with wave.open(samples, 'wb') as audio:
    audio.setparams((1, 2, 24000, 0, 'NONE', 'not compressed'))
    audio.writeframes(b'\x01\x00' * 12)
calls = []
def upstream(port, method, path, body):
    calls.append(json.loads(body)['input'])
    return (500, 'application/json', b'Internal Server Error') if len(calls) == 1 else (200, 'audio/wav', samples.getvalue())

with patch.object(fish, 'gpu_available', return_value=True), patch.object(fish, 'upstream', side_effect=upstream):
    text = 'One sentence. Another sentence. ' * 5
    status, _, output = fish.render_gpu(json.dumps({'input': text}).encode(), time.monotonic() + 10)
    assert status == 200 and len(calls) == 3
    assert ' '.join(calls[1:]).split() == text.split()
    with wave.open(io.BytesIO(output), 'rb') as audio:
        assert audio.getnframes() == 24
print('Verified exact WAV headers for speech verification and generic CUDA failure recovery.')

if shutil.which('ffmpeg') and shutil.which('ffprobe'):
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp)
        voice, cue = directory / 'voice.wav', directory / 'cue.wav'
        # Distinct test signals for exercising the mixer, not production music.
        for path, frequency, length in ((voice, 440, 12), (cue, 800, 8)):
            subprocess.run(['ffmpeg', '-v', 'error', '-f', 'lavfi', '-i',
                            f'sine=frequency={frequency}:duration={length}', str(path)], check=True)
        target = directory / 'podcast.mp3'
        report = mastering.master('ffmpeg', 'ffprobe', voice, target, cue=cue)
        assert report['music'] and report['cue_count'] == 2
        assert abs(mastering.duration('ffprobe', target) - 12) < 0.25
        target = directory / 'narration.m4b'
        report = mastering.master('ffmpeg', 'ffprobe', voice, target, audiobook=True)
        assert not report['music'] and report['target_lufs'] == -20
        # The real audiobook entry point retains navigation and safely resumes
        # after a successful mastering stage without adding music again.
        output = directory / 'book-output'
        output.mkdir()
        metadata = directory / 'chapter-metadata.txt'
        metadata.write_text(';FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=6000\ntitle=One\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=6000\nEND=12000\ntitle=Two\n')
        book = output / 'book.m4b'
        subprocess.run(['ffmpeg', '-v', 'error', '-i', str(voice), '-i', str(metadata),
                        '-map', '0:a', '-map_chapters', '1', '-c:a', 'aac', str(book)], check=True)
        manifest = directory / 'manifest.json'
        manifest.write_text(json.dumps({'chapters': [{'id': 'one'}, {'id': 'two'}]}))
        command = [sys.executable, str(ROOT / 'tools/audiobook-production.py'), '--ffmpeg', 'ffmpeg',
                   '--ffprobe', 'ffprobe', '--output', str(output), '--manifest', str(manifest), '--cue', str(cue)]
        subprocess.run(command, check=True)
        mastered = book.read_bytes()
        subprocess.run(command, check=True)
        assert book.read_bytes() == mastered
        chapters = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-show_chapters', '-of', 'json', str(book)]))['chapters']
        assert len(chapters) == 2 and abs(float(chapters[1]['start_time']) - 6) < 0.05
    print('Verified two-pass mastering, optional cues, and unchanged spoken duration.')
