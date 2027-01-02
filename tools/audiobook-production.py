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
import math
import unicodedata
from pathlib import Path
from urllib.request import Request, urlopen
from audio_mastering import master


def run(*args):
    return subprocess.run(args, check=True, capture_output=True).stdout


def words(text):
    text = unicodedata.normalize('NFKC', text)
    text = re.sub(r'\[(?:thoughtfully|slows down to explain|curiously|pause|short pause|long pause|break|voxloom transition)\]', '', text, flags=re.I)
    text = re.sub(r'\b(?:[A-Za-z]\s+){2,}[A-Za-z]\b', lambda m: ''.join(m.group().split()), text)
    text = re.sub(r'\b(?:[A-Z]\s+)+[A-Z]\b', lambda m: ''.join(m.group().split()), text)
    text = text.replace('%', ' percent ').replace('&', ' and ')
    text = text.replace('×', ' times ').replace('=', ' equals ').replace('@', ' at ')
    text = re.sub(r'\bet\s+al\b', 'and others', text, flags=re.I)
    text = re.sub(r'(?<=[A-Za-z])(?=\d)|(?<=\d)(?=[A-Za-z])', ' ', text)
    text = re.sub(r'(?<=\d),(?=\d{3}(?:\D|$))', '', text)
    text = re.sub(r'\bvs\b', 'versus', text, flags=re.I)
    digit_names = ['zero','one','two','three','four','five','six','seven','eight','nine','ten','eleven','twelve','thirteen','fourteen','fifteen','sixteen','seventeen','eighteen','nineteen']
    tens = ['', '', 'twenty', 'thirty', 'forty', 'fifty', 'sixty', 'seventy', 'eighty', 'ninety']
    def number(value):
        if value < 20:
            return digit_names[value]
        if value < 100:
            return tens[value//10] + (' ' + number(value%10) if value%10 else '')
        if value < 1000:
            return number(value//100) + ' hundred' + (' ' + number(value%100) if value%100 else '')
        if value < 1000000:
            return number(value//1000) + ' thousand' + (' ' + number(value%1000) if value%1000 else '')
        return ' '.join(digit_names[int(char)] for char in str(value))
    def decimal(match):
        whole, fraction = match.group().split('.')
        if not any(d != '0' for d in fraction):
            fraction = ''
        return number(int(whole)) + (' point ' + ' '.join(digit_names[int(d)] for d in fraction) if fraction else '')
    text = re.sub(r'\b\d{1,9}\.\d+\b', decimal, text)
    def integer(match):
        raw = match.group()
        value = int(raw)
        if len(raw) > 1 and raw.startswith('0'):
            return ' '.join(digit_names[int(d)] for d in raw)
        if 2010 <= value <= 2099:
            return 'twenty ' + number(value % 100)
        return number(value)
    text = re.sub(r'\b\d{1,9}\b', integer, text)
    text = text.casefold().replace('sequel', 'sql')
    text = re.sub(r'\barxiv\b', 'archive', text)
    text = re.sub(r'\bgenai\b', 'gen ai', text)
    text = re.sub(r'\btwo thousand(?: and)? (twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety|ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen|seventeen|eighteen|nineteen)\b', r'twenty \1', text)
    text = re.sub(r'\b(hundred|thousand)[\s,]+and[\s,]+(?=one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen|seventeen|eighteen|nineteen|twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety)', r'\1 ', text)
    return re.findall(r'\w+', text)


def alignment(expected, actual):
    """Measure omissions separately from insertion and wording precision."""
    if not expected:
        return {'expected_words': 0, 'actual_words': len(actual), 'coverage': 0, 'largest_omission': 0}
    matched, largest, offset = 0, 0, 0
    # Bounded sequential alignment avoids quadratic work on book-length text.
    for start in range(0, len(expected), 1500):
        part = expected[start:start+1500]
        end = len(actual) if start + len(part) == len(expected) else min(len(actual), offset + len(part) + 300)
        window = actual[offset:end]
        blocks = difflib.SequenceMatcher(a=part, b=window, autojunk=False).get_matching_blocks()
        matched += sum(block.size for block in blocks)
        previous = 0
        last = offset
        for block in blocks:
            largest = max(largest, block.a-previous)
            previous = block.a+block.size
            if block.size:
                last = offset+block.b+block.size
        offset = last
    return {'expected_words':len(expected), 'actual_words':len(actual),
            'coverage':matched/len(expected), 'largest_omission':largest,
            'matched_words':matched}


def probe_audio(ffprobe, path):
    return json.loads(run(ffprobe, '-v', 'error', '-show_chapters', '-show_format', '-of', 'json', str(path)))


def transcribe_interval(ffmpeg, url, audio, start, end, target):
    length = end-start
    count = max(1, math.ceil(length/60))
    return ' '.join(transcribe(ffmpeg, url, audio, start + index*length/count, length/count, target)
                    for index in range(count))


def verify_recording(ffmpeg, ffprobe, url, path, expected, plans=None):
    probe = probe_audio(ffprobe, path)
    chapters = probe.get('chapters', [])
    if len(chapters) != len(expected):
        raise ValueError(f'Expected {len(expected)} chapters, found {len(chapters)}')
    reports = []
    with tempfile.TemporaryDirectory() as temp:
        for index, (chapter, intended) in enumerate(zip(chapters, expected)):
            start, end = float(chapter['start_time']), float(chapter['end_time'])
            if end <= start:
                raise ValueError('Invalid chapter timing')
            source_words = words(intended)
            planned = words(' '.join(plans[index]['sentences'])) if plans else source_words
            source_match = alignment(source_words, planned)
            heard = transcribe_interval(ffmpeg, url, path, start, end, Path(temp)/'sample.wav') if url else ''
            speech_match = alignment(planned, words(heard))
            source_ok = source_match['coverage'] >= .98 and source_match['largest_omission'] < 10
            speech_ok = bool(url) and speech_match['coverage'] >= .95 and speech_match['largest_omission'] < 10 and speech_match['actual_words'] <= max(len(planned)+3, len(planned)*1.15)
            wpm = len(planned)*60/(end-start)
            reports.append({'chapter':index+1,'block':plans[index]['block'] if plans else None,
                            'duration_seconds':round(end-start, 3), 'words_per_minute':round(wpm, 1),
                            'source_to_narration':source_match, 'narration_to_audio':speech_match,
                            'actual_transcript':heard, 'source_passed':source_ok, 'speech_passed':speech_ok,
                            'duration_warning':len(planned)>100 and not 90<=wpm<=220,
                            'passed':source_ok and speech_ok})
    return reports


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
            if previous.get('production_version') == 4 and previous.get('audio_sha256') == digest(original):
                if candidate == temporary:
                    temporary.replace(report_path)
                return
    manifest = json.loads(args.manifest.read_text())['chapters']
    plan_path = args.output.parent / 'narration-plan.json'
    repair_path = args.output.parent / 'narration-repair.json'
    if not args.verify_url or not plan_path.is_file():
        raise ValueError('Complete audiobook verification requires the narration plan and speech verifier')
    plans = json.loads(plan_path.read_text())
    if len(plans) != len(manifest):
        raise ValueError('Narration plan does not cover every source chapter')
    expected = [(args.manifest.parent / chapter['file']).read_text() for chapter in manifest]
    if any(hashlib.sha256(text.encode()).hexdigest() != chapter['sha256'] for text, chapter in zip(expected, manifest)):
        raise ValueError('Source chapter changed after extraction')
    probe = probe_audio(args.ffprobe, original)
    chapters = probe.get('chapters', [])
    if len(chapters) != len(manifest):
        raise ValueError(f'Expected {len(manifest)} chapters, found {len(chapters)}')
    mastered = original.with_name('.mastered.m4b')
    mix = master(args.ffmpeg, args.ffprobe, original, mastered, cue=args.cue,
                 transitions=[float(chapter['start_time']) for chapter in chapters[1:]], audiobook=True)
    checked = json.loads(run(args.ffprobe, '-v', 'error', '-show_chapters', '-of', 'json', str(mastered)))
    if len(checked.get('chapters', [])) != len(manifest):
        raise RuntimeError('Mastering lost chapter navigation')
    report = verify_recording(args.ffmpeg, args.ffprobe, args.verify_url, mastered, expected, plans)
    quality_path = args.output.parent / 'audiobook-quality.json'
    quality_path.write_text(json.dumps(report, indent=2))
    if any(not chapter['source_passed'] for chapter in report):
        raise RuntimeError('Narration plan omitted original source text; check source coverage report')
    failed = [chapter['block'] for chapter in report if not chapter['speech_passed']]
    if failed:
        # Only verified speech discrepancies invalidate converter chapters.
        repair_path.write_text(json.dumps(failed))
        mastered.unlink(missing_ok=True)
        original.unlink()
        raise RuntimeError(f'Final audio failed transcript verification in {len(failed)} chapter(s); those chapters will be regenerated')
    repair_path.unlink(missing_ok=True)
    mix.update({'production_version': 4, 'audio_sha256': digest(mastered), 'chapters_verified': len(report),
                'source_words':sum(chapter['source_to_narration']['expected_words'] for chapter in report),
                'narration_words':sum(chapter['narration_to_audio']['expected_words'] for chapter in report),
                'verified_words':sum(chapter['narration_to_audio']['matched_words'] for chapter in report)})
    temporary.write_text(json.dumps(mix, indent=2))
    mastered.replace(original)
    temporary.replace(report_path)


if __name__ == '__main__':
    main()
