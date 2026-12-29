"""Validate chapter boundaries and master narration without changing chapter timing."""
import argparse
import base64
import difflib
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path
from urllib.request import Request, urlopen


def run(*args):
    return subprocess.run(args, check=True, capture_output=True).stdout


def words(text):
    return re.findall(r'[\w]+', text.casefold())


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
    files = list(args.output.rglob('*.m4b'))
    if len(files) != 1:
        raise ValueError('Expected a single chapter-indexed M4B')
    original = files[0]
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
    cmd = [args.ffmpeg, '-v', 'error', '-nostdin', '-y', '-i', str(original)]
    if args.cue and Path(args.cue).is_file():
        cmd += ['-i', args.cue, '-filter_complex', '[1:a]atrim=0:8,afade=t=out:st=6:d=2,volume=0.15[cue];[0:a][cue]amix=inputs=2:duration=first:normalize=0,loudnorm=I=-20:TP=-3:LRA=11[out]', '-map', '[out]']
    else:
        cmd += ['-map', '0:a:0', '-af', 'loudnorm=I=-20:TP=-3:LRA=11']
    cmd += ['-map_metadata','0','-map_chapters','0','-c:a','aac','-b:a','96k',str(mastered)]
    run(*cmd)
    checked = json.loads(run(args.ffprobe, '-v', 'error', '-show_chapters', '-of', 'json', str(mastered)))
    if len(checked.get('chapters', [])) != len(manifest):
        raise RuntimeError('Mastering lost chapter navigation')
    mastered.replace(original)


if __name__ == '__main__':
    main()
