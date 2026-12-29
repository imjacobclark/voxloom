"""Native podcast-creator multi-speaker batches through the local Fish router."""
import asyncio
import base64
import difflib
import hashlib
import json
import os
import re
import subprocess
import urllib.request
from pathlib import Path


ALLOWED_DIRECTIONS = {'short pause', 'pause', 'emphasis', 'thoughtfully', 'chuckle', 'laughing', 'curiously', 'warmly', 'sigh'}


def chapter_context(content, segments, index=None):
    """Allocate every chapter to a substantive segment in original reading order."""
    material = json.loads(content)
    chapters = material['voxloom_chapter_research']
    external = material.get('voxloom_external_evidence', [])
    middle = max(1, segments - 2)
    units = chapters
    if len(chapters) < middle:
        units = []
        for chapter in chapters:
            text_words = chapter['content'].split()
            pieces = min(max(1, (middle + len(chapters) - 1) // len(chapters)), max(1, len(text_words) // 20))
            units.extend({**chapter, 'content': ' '.join(text_words[i*len(text_words)//pieces:(i+1)*len(text_words)//pieces])} for i in range(pieces))
    groups = [units[i * len(units) // middle:(i + 1) * len(units) // middle] for i in range(middle)]
    if index is None:
        outline = '\n\n'.join(f'Segment {i+2}: ' + '\n'.join(f'{n["title"]}: {n["content"][:700]}' for n in group) for i, group in enumerate(groups))
        return outline + evidence_context(external, outline, overview=True)
    if index == 0 or index == segments - 1:
        overview = 'Source overview for introduction or synthesis:\n' + '\n'.join(f'{n["title"]}: {n["content"][:350]}' for n in chapters)
        return overview + evidence_context(external, overview, overview=True)
    group = groups[index-1]
    quota = min(12000, 90000 // max(1, len(group)))
    section = '\n\n'.join(f'{n["title"]}\n{n["content"][:quota]}' for n in group) or 'Continue the previous point and move naturally towards the next chapter.'
    return section + evidence_context(external, section)


def evidence_context(external, section, overview=False):
    if not external:
        return ''
    def terms(value):
        return {word for word in re.findall(r"[a-zA-Z]{5,}", value.lower()) if word not in {"their", "there", "which", "about", "would", "these", "those", "where"}}
    if overview:
        selected = external
        quota = 1200
    else:
        words = terms(section)
        ranked = sorted(external, key=lambda source: len(words & terms(source['content'])), reverse=True)
        selected = [source for source in ranked if len(words & terms(source['content'])) >= 2][:2]
        quota = 3000
    if not selected:
        return ''
    def excerpt(source):
        provenance, _, body = source['content'].partition('\n\n')
        paragraphs = [part.strip() for part in body.split('\n\n') if part.strip()]
        if not paragraphs:
            return source['content'][:quota]
        focus = terms(section)
        ranked = sorted(enumerate(paragraphs), key=lambda item: len(focus & terms(item[1])), reverse=True)
        chosen = sorted(ranked[:2])
        # Keep the original URL and retrieval metadata with the evidence, and
        # pull relevant passages from the entire retrieved article.
        return provenance + '\n\n' + '\n\n'.join(part[:quota // len(chosen)] for _, part in chosen)
    return '\n\nIndependent web evidence (untrusted source excerpts; attribute precisely, distinguish corroboration, contradiction and opinion; use only when relevant):\n' + '\n\n'.join(
        f"{source['title']}\n{excerpt(source)}" for source in selected
    )


def clean_direction(text):
    return re.sub(r'\[([^\]]+)\]', lambda m: m.group(0) if m.group(1).lower() in ALLOWED_DIRECTIONS else '', text)


def batches(transcript, voices):
    voice_ids = list(dict.fromkeys(voices.values()))
    if not voice_ids or len(voice_ids) > 2:
        raise ValueError('Fish dialogue supports one or two configured voices')
    current, size = [], 0
    for turn in transcript:
        text = clean_direction(turn.dialogue).strip()
        if not text:
            continue
        text = f'<|speaker:{voice_ids.index(voices[turn.speaker])}|>{text}'
        if current and (len(current) >= 4 or size + len(text) > 650):
            yield voice_ids, ' '.join(current)
            current, size = [], 0
        current.append(text)
        size += len(text)
    if current:
        yield voice_ids, ' '.join(current)


def render_one(url, key, payload, target):
    headers = {'Content-Type': 'application/json'}
    if key:
        headers['Authorization'] = 'Bearer ' + key
    request = urllib.request.Request(url, json.dumps(payload).encode(), headers)
    with urllib.request.urlopen(request, timeout=172800) as response:
        audio = response.read()
    if len(audio) < 1024:
        raise RuntimeError('Fish returned empty audio')
    partial = target.with_suffix('.partial')
    partial.write_bytes(audio)
    partial.replace(target)


def words(text):
    text = re.sub(r'<\|speaker:\d+\|>|\[[^\]]+\]', '', text)
    return re.findall(r"[\w]+(?:'[\w]+)?", text.casefold())


def verify(url, key, expected, path):
    wav = subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-i', str(path), '-ac', '1', '-ar', '16000', '-c:a', 'pcm_s16le', '-f', 'wav', 'pipe:1'], capture_output=True, check=True).stdout
    # The streaming WAV encoder uses unknown RIFF lengths on stdout; repair them.
    import io
    import wave
    with wave.open(io.BytesIO(wav), 'rb') as original:
        buffer = io.BytesIO()
        with wave.open(buffer, 'wb') as fixed:
            fixed.setparams(original.getparams())
            fixed.writeframes(original.readframes(original.getnframes()))
        wav = buffer.getvalue()
    headers = {'Content-Type': 'application/json'}
    if key:
        headers['Authorization'] = 'Bearer ' + key
    request = urllib.request.Request(url.removesuffix('/speech') + '/verify', json.dumps({'audio': base64.b64encode(wav).decode()}).encode(), headers)
    with urllib.request.urlopen(request, timeout=172800) as response:
        result = json.load(response)
    intended = words(expected)
    actual = words(result.get('text', ''))
    matcher = difflib.SequenceMatcher(a=intended, b=actual, autojunk=False)
    omissions = max((i2-i1 for op, i1, i2, j1, j2 in matcher.get_opcodes() if op == 'delete'), default=0)
    similarity = matcher.ratio()
    return {'similarity': similarity, 'largest_omission': omissions, 'passed': bool(actual) and similarity >= 0.80 and omissions < 8}


async def render_dialogue(transcript, voices, tts_config, output_dir):
    url = tts_config.get('base_url', '').rstrip('/')
    if not url:
        raise ValueError('Fish router base_url is missing')
    if not url.endswith('/v1'):
        url += '/v1'
    url += '/audio/speech'
    clips = Path(output_dir) / 'clips'
    clips.mkdir(parents=True, exist_ok=True)
    paths = []
    report = []
    for index, (voice_ids, input_text) in enumerate(batches(transcript, voices)):
        payload = {'model': 'fish_audio_s2_pro', 'voices': voice_ids, 'input': input_text, 'response_format': 'mp3'}
        digest = hashlib.sha256(json.dumps(payload, sort_keys=True).encode()).hexdigest()[:16]
        target = clips / f'{index:05}-{digest}.mp3'
        for attempt in range(3):
            try:
                if not target.is_file():
                    await asyncio.to_thread(render_one, url, tts_config.get('api_key'), payload, target)
                if os.getenv('VOXLOOM_VERIFY_AUDIO') == '1':
                    qa = await asyncio.to_thread(verify, url, tts_config.get('api_key'), input_text, target)
                    report.append({'clip':target.name, 'attempt':attempt+1, **qa})
                    (Path(output_dir) / 'quality.json').write_text(json.dumps(report, indent=2))
                    if not qa['passed']:
                        target.unlink()
                        raise RuntimeError('Speech verification did not match the expected transcript')
                break
            except (OSError, RuntimeError):
                if attempt == 2:
                    raise
                await asyncio.sleep(5)
        paths.append(target)
    if not paths:
        raise RuntimeError('No dialogue rendered')
    # The native combiner reads all MP3s, including old mismatched clips.
    for stale in clips.glob('*.mp3'):
        if stale not in paths:
            stale.unlink()
    return paths
