"""Validate chapter boundaries and master narration without changing chapter timing."""
import argparse
import base64
import difflib
import hashlib
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path
from urllib.request import Request, urlopen
from audio_mastering import master


def run(*args):
    return subprocess.run(args, check=True, capture_output=True).stdout


def words(text):
    return re.findall(r'[\w]+', text.casefold())


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def transcribe(ffmpeg, url, audio, start, duration, target):
    run(ffmpeg, '-nostdin', '-v', 'error', '-y', '-ss', str(start), '-i', str(audio), '-t', str(duration), '-ac', '1', '-ar', '16000', '-c:a', 'pcm_s16le', str(target))
    request = Request(url, json.dumps({'audio':base64.b64encode(target.read_bytes()).decode()}).encode(), {'Content-Type':'application/json'})
    with urlopen(request, timeout=172800) as response:
        return json.load(response).get('text', '')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--ffmpeg', required=True)
    parser.add_argument('--ffprobe', required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--manifest', type=Path, required=True)
    parser.add_argument('--verify-url')
    parser.add_argument('--cue')
    args = parser.parse_args()
    files = [path for path in args.output.rglob('*.m4b')
             if not any(part.startswith('.') for part in path.relative_to(args.output).parts)]
    if len(files) != 1:
        raise ValueError('Expected a single chapter-indexed M4B')
    original = files[0]
    report_path = args.output.parent / 'mastering.json'
    temporary = report_path.with_suffix('.partial')
    for candidate in (temporary, report_path):
        if candidate.is_file():
            previous = json.loads(candidate.read_text())
            if previous.get('production_version') == 3 and previous.get('audio_sha256') == digest(original):
                if candidate == temporary:
                    temporary.replace(report_path)
                return
    manifest = json.loads(args.manifest.read_text())['chapters']
    probe = json.loads(run(args.ffprobe, '-v', 'error', '-show_chapters', '-show_format', '-of', 'json', str(original)))
    chapters = probe.get('chapters', [])
    if len(chapters) != len(manifest):
        raise ValueError(f'Expected {len(manifest)} chapters, found {len(chapters)}')
    report = []
    if args.verify_url:
        with tempfile.TemporaryDirectory() as temp:
            for chapter, expected in zip(chapters, manifest):
                start, end = float(chapter['start_time']), float(chapter['end_time'])
                actual = []
                for at in range(int(start), int(end) + 1, 60):
                    if end - max(start, at) > 0.5:
                        actual.append(transcribe(args.ffmpeg, args.verify_url, original, max(start, at), min(60, end-max(start, at)), Path(temp)/'sample.wav'))
                intended = words((args.manifest.parent / expected['file']).read_text())
                heard = words(' '.join(actual))
                similarity = difflib.SequenceMatcher(a=intended, b=heard, autojunk=False).ratio()
                report.append({'chapter':expected['id'], 'similarity':similarity, 'passed':bool(heard) and similarity >= 0.72})
                (args.output.parent / 'audiobook-quality.json').write_text(json.dumps(report, indent=2))
                if not report[-1]['passed']:
                    raise RuntimeError(f'Chapter {expected["id"]} failed transcript verification')
    mastered = original.with_name('.mastered.m4b')
    mix = master(args.ffmpeg, args.ffprobe, original, mastered, cue=args.cue,
                 transitions=[float(chapter['start_time']) for chapter in chapters[1:]], audiobook=True)
    checked = json.loads(run(args.ffprobe, '-v', 'error', '-show_chapters', '-of', 'json', str(mastered)))
    if len(checked.get('chapters', [])) != len(manifest):
        raise RuntimeError('Mastering lost chapter navigation')
    mix.update({'production_version': 3, 'audio_sha256': digest(mastered)})
    temporary.write_text(json.dumps(mix, indent=2))
    mastered.replace(original)
    temporary.replace(report_path)


if __name__ == '__main__':
    main()
