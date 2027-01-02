"""Native podcast-creator multi-speaker batches through the local Fish router."""
import asyncio
import base64
import difflib
import hashlib
import json
import os
import re
import subprocess
import shutil
import urllib.request
from pathlib import Path


ALLOWED_DIRECTIONS = {
    'short pause', 'pause', 'long pause', 'emphasis', 'thoughtfully', 'chuckle',
    'laughing', 'curiously', 'warmly', 'sigh', 'genuinely surprised',
    'slows down to explain', 'with quiet conviction', 'amused disbelief',
    'thoughtful pause', 'with growing excitement', 'calmly', 'softly',
    'confidently', 'with concern', 'skeptically', 'with a smile', 'in a lower voice',
    'quickly', 'measured pace', 'with gentle emphasis', 'reflectively',
    'with a brief laugh', 'earnestly', 'whispering', 'takes a breath',
}
STUDIO_VOICES = {'af_heart': 'studio_host_a', 'am_michael': 'studio_host_b'}
TRANSITION_MARKER = '[voxloom transition]'
WORD_LIMITS = {'brief': 650, 'deep_dive': 5800, 'technical': 5800, 'chapter_companion': 2800, 'debate': 4200, 'critique': 3200, 'documentary': 6500, 'fiction': 4200}


def word_limit(format_name, length='standard'):
    total = WORD_LIMITS.get(format_name, WORD_LIMITS['deep_dive'])
    if format_name == 'brief':
        return total
    return int(total * {'short': 0.6, 'long': 1.25}.get(length, 1))


def segment_word_limit(format_name, segments, index, length='standard', maximum=None):
    total = min(word_limit(format_name, length), maximum) if maximum else word_limit(format_name, length)
    if segments <= 1:
        return total
    if segments == 2:
        return total // 2
    if segments == 3:
        return int(total * (0.20, 0.55, 0.25)[index])
    return int(total * (0.12 if index == 0 else 0.18 if index == segments - 1 else 0.70 / (segments - 2)))


def episode_segment_budget(format_name, segments, index, length, maximum, used):
    total = min(word_limit(format_name, length), maximum or word_limit(format_name, length))
    remaining = total - used
    if remaining <= 0:
        raise ValueError('Episode word budget exhausted')
    left = segments - index
    if left == 1:
        return remaining, remaining
    # Reserve a meaningful share of the budget for every remaining segment.
    # Earlier segments may use spare words, but cannot starve the conclusion.
    floor = min(100, remaining // left)
    reserve = floor * (left - 1)
    weights = [max(1, segment_word_limit(format_name, segments, i, length, maximum)) for i in range(index, segments)]
    soft = min(remaining - reserve, max(floor, remaining * weights[0] // sum(weights)))
    return soft, min(remaining - reserve, max(soft, soft * 5 // 4))


def spoken_words(transcript):
    return sum(len(re.sub(r'\[[^]]*\]', '', turn.dialogue).split()) for turn in transcript)


DIRECTION_GUIDANCE = (
    'Use Fish Audio performance cues in square brackets at meaningful moments, '
    'placing them immediately before the phrase they affect. Vary the length of turns. '
    'One host guides the audience with curious questions and concise summaries; the other '
    'explains specific examples, challenges assumptions and admits uncertainty. Let each '
    'respond to what the other actually said. Avoid repetitive agreement, forced laughter, '
    'filler and theatrical narration. Use quiet pauses for difficult ideas. Choose sparingly '
    'from these exact directions: ' + ', '.join(sorted(ALLOWED_DIRECTIONS)) + '. '
    'Do not speak the directions, invent vocal reactions to serious topics, or add stage '
    'directions that are not in this list. Speak technical names and initialisms intelligibly, '
    'explain meaningful punctuation and code operations in natural language, and use consistent '
    'pronunciation throughout. Never read evidence identifiers, URLs, citation markup or pronunciation notes aloud.'
)


def complete_excerpt(text, limit):
    """Use complete paragraphs or sentences within a character budget."""
    if len(text) <= limit:
        return text
    parts = re.split(r'(?<=[.!?])\s+|\n+', text)
    selected = []
    for part in parts:
        if len(' '.join(selected + [part])) > limit:
            break
        selected.append(part)
    return ' '.join(selected) + ('\n[Additional source passages available]' if selected else '[Long passage omitted from this excerpt]')


async def hydrate_primary_context(content):
    material = json.loads(content)
    for source in material.get('voxloom_primary_evidence', []):
        if source.get('hydrate'):
            from open_notebook.domain.notebook import Source
            original = await Source.get(source['source_id'])
            text = original.full_text or ''
            if hashlib.sha256(text.encode()).hexdigest() != source['content_sha256']:
                raise ValueError('Primary Notebook source changed during production; refresh the source revision')
            source['content'] = text
    return json.dumps(material, ensure_ascii=False)


def relevant_passages(sources, query, budget=14000):
    """Rank complete passages across the original documents, preserving provenance."""
    terms = set(re.findall(r'[\w-]{4,}', query.casefold()))
    ranked = []
    for source in sources:
        for index, paragraph in enumerate(re.split(r'\n+|(?<=[.!?])\s+(?=[A-Z])', source['content'])):
            paragraph = paragraph.strip()
            if not paragraph:
                continue
            overlap = len(terms & set(re.findall(r'[\w-]{4,}', paragraph.casefold())))
            if overlap:
                ranked.append((overlap, index, source, paragraph))
    ranked.sort(key=lambda item: (-item[0], item[1]))
    selected = []
    remaining = budget
    for _, _, source, passage in ranked:
        entry = f"{source['title']} (evidence ID {source['source_id']})\n{passage}"
        if len(entry) <= remaining:
            selected.append(entry)
            remaining -= len(entry) + 2
        if remaining < 300:
            break
    return '\n\n'.join(selected)


def evidence_catalog(material, query):
    """Select source passages with stable short IDs and authoritative source metadata."""
    terms = set(re.findall(r'\w{4,}', query.casefold()))
    catalog = {}
    groups = [(material.get('voxloom_primary_evidence', []), 18000, 'source_id'),
              (material.get('voxloom_chapter_research', []), 8000, 'note_id'),
              (material.get('voxloom_external_evidence', []), 7000, 'source_id')]
    for sources, budget, id_key in groups:
        ranked = []
        for source in sources:
            for index, paragraph in enumerate(re.split(r'\n+|(?<=[.!?])\s+(?=[A-Z])', source['content'])):
                paragraph = paragraph.strip()
                if not paragraph or len(paragraph) > 4000:
                    continue
                overlap = len(terms & set(re.findall(r'\w{4,}', paragraph.casefold())))
                ranked.append((overlap, index, source, paragraph))
        ranked.sort(key=lambda item: (-item[0], item[1], item[2].get(id_key, '')))
        for _, _, source, paragraph in ranked:
            source_id = source.get(id_key)
            if not source_id or len(paragraph) + 120 > budget:
                continue
            identity = f'P{len(catalog)+1:03d}'
            if not any(entry['source_id'] == source_id and entry['excerpt'] == paragraph for entry in catalog.values()):
                catalog[identity] = {'source_id': source_id, 'title': source['title'], 'excerpt': paragraph}
                budget -= len(paragraph) + 120
    return catalog


def normalize_evidence(text):
    import unicodedata
    return ' '.join(re.findall(r'\w+', unicodedata.normalize('NFKC', text).casefold()))


def resolve_evidence(references, catalog):
    """Resolve cited passage IDs to exact original excerpts, never generated quotes."""
    resolved, invalid = [], []
    for reference in references:
        if not isinstance(reference, dict):
            invalid.append(reference)
            continue
        passage_id = reference.get('passage_id')
        if not isinstance(passage_id, str) or passage_id not in catalog:
            excerpt = reference.get('excerpt')
            quote = normalize_evidence(excerpt) if isinstance(excerpt, str) else ''
            matches = [key for key, passage in catalog.items() if len(quote.split()) >= 4 and quote in normalize_evidence(passage['excerpt'])]
            if len(matches) != 1:
                invalid.append(reference)
                continue
            passage_id = matches[0]
        resolved.append({**catalog[passage_id], 'passage_id': passage_id, 'claim': reference.get('claim', '')})
    return resolved, invalid


def audit_issues(verdict, context, turn_count, catalog=None):
    """Separate material defects from optional editorial advice."""
    if not isinstance(verdict, dict) or not isinstance(verdict.get('passed'), bool) or not isinstance(verdict.get('issues'), list) or not isinstance(verdict.get('evidence'), list):
        raise ValueError('Editorial audit returned an invalid verdict')
    blocking = []
    advisory = []
    identifiers = list(re.finditer(r'\((?:evidence ID|note ID)\s+([^\s)]+)\)', context))
    passages = {}
    for index, match in enumerate(identifiers):
        end = identifiers[index+1].start() if index+1 < len(identifiers) else len(context)
        passages.setdefault(match[1], []).append(' '.join(context[match.end():end].split()).casefold())
    for issue in verdict['issues']:
        if not isinstance(issue, dict) or issue.get('severity') not in ('material', 'advisory') or not isinstance(issue.get('instruction'), str):
            raise ValueError('Editorial audit returned an invalid issue')
        if issue.get('severity') == 'material':
            if not isinstance(issue.get('turn'), int) or not 0 <= issue['turn'] < turn_count:
                issue = {**issue, 'turn': None}
            blocking.append(issue)
        else:
            advisory.append(issue)
    if catalog is not None:
        resolved, invalid = resolve_evidence(verdict['evidence'], catalog)
        verdict['evidence'] = resolved
        if invalid:
            blocking.append({'turn': None, 'severity': 'material', 'audit_reference': True, 'instruction': 'Select the exact supporting passage IDs from the supplied catalogue.'})
    for reference in verdict['evidence'] if catalog is None else []:
        excerpt = reference.get('excerpt', '') if isinstance(reference, dict) else ''
        if not isinstance(excerpt, str) or not excerpt.strip() or not isinstance(reference.get('source_id'), str) or not any(' '.join(excerpt.split()).casefold() in passage for passage in passages.get(reference['source_id'], [])):
            blocking.append({'turn': None, 'severity': 'material', 'audit_reference': True, 'instruction': 'Provide a valid evidence ID and exact supporting passage.'})
    if not verdict['evidence']:
        blocking.append({'turn': None, 'severity': 'material', 'audit_reference': True, 'instruction': 'Identify support for the substantive claims.'})
    if not verdict['passed'] and not blocking and not advisory:
        blocking.append({'turn': None, 'severity': 'material', 'instruction': 'Explain the outstanding factual concern.'})
    return blocking, advisory


def checkpoint_file(job, production, category, identity, suffix='.json'):
    """Persist job-scoped, revision-keyed work outside transient episode directories."""
    import uuid
    root = os.getenv('VOXLOOM_TRACE_DIR')
    if not root or not job or not production.get('source_revision'):
        return None
    try:
        if str(uuid.UUID(job)) != job:
            return None
        directory = Path(root) / job
        if not directory.is_dir() or directory.is_symlink():
            return None
        cache = directory / 'checkpoints'
        cache.mkdir(exist_ok=True)
        if cache.is_symlink():
            return None
        key = hashlib.sha256(json.dumps([production, category, identity], sort_keys=True, default=str).encode()).hexdigest()
        return cache / (key + suffix)
    except (OSError, ValueError, TypeError):
        return None


def save_checkpoint(path, value):
    if path is None:
        return
    try:
        partial = path.with_suffix('.partial')
        partial.write_text(value, encoding='utf-8')
        partial.replace(path)
    except OSError:
        pass


def load_checkpoint(path, parser):
    if path is None or not path.is_file():
        return None
    try:
        return parser(path.read_text(encoding='utf-8'))
    except Exception:
        return None


def chapter_context(content, segments, index=None):
    """Allocate every chapter to a substantive segment in original reading order."""
    material = json.loads(content)
    chapters = material['voxloom_chapter_research']
    external = material.get('voxloom_external_evidence', [])
    primary = material.get('voxloom_primary_evidence', [])
    middle = max(1, segments - 2)
    units = chapters
    if len(chapters) < middle:
        units = []
        for chapter in chapters:
            sentences = re.split(r'(?<=[.!?])\s+|\n+', chapter['content'])
            pieces = min(max(1, (middle + len(chapters) - 1) // len(chapters)), max(1, len(sentences)))
            units.extend({**chapter, 'content': ' '.join(sentences[i*len(sentences)//pieces:(i+1)*len(sentences)//pieces])} for i in range(pieces))
    groups = [units[i * len(units) // middle:(i + 1) * len(units) // middle] for i in range(middle)]
    if index is None:
        quota = min(4000, max(400, 18000 // max(1, len(units))))
        outline = '\n\n'.join(f'Segment {i+2}: ' + '\n'.join(f'{n["title"]} (note ID {n.get("note_id", "unknown")}): {complete_excerpt(n["content"], quota)}' for n in group) for i, group in enumerate(groups))
        return outline + '\n\nPrimary evidence:\n' + relevant_passages(primary, outline) + evidence_context(external, outline, overview=True)
    if index == 0 or index == segments - 1:
        quota = min(8000, max(400, 18000 // max(1, len(chapters))))
        overview = 'Source overview for introduction or synthesis:\n' + '\n'.join(f'{n["title"]} (note ID {n.get("note_id", "unknown")}): {complete_excerpt(n["content"], quota)}' for n in chapters)
        return overview + '\n\nPrimary evidence:\n' + relevant_passages(primary, overview) + evidence_context(external, overview, overview=True)
    group = groups[index-1]
    quota = min(8000, 18000 // max(1, len(group)))
    section = '\n\n'.join(f'{n["title"]} (note ID {n.get("note_id", "unknown")})\n{complete_excerpt(n["content"], quota)}' for n in group) or 'Continue the previous point and move naturally towards the next chapter.'
    return section + '\n\nPrimary evidence:\n' + relevant_passages(primary, section) + evidence_context(external, section)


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
            return complete_excerpt(source['content'], quota)
        focus = terms(section)
        ranked = sorted(enumerate(paragraphs), key=lambda item: len(focus & terms(item[1])), reverse=True)
        chosen = sorted(ranked[:2])
        # Keep the original URL and retrieval metadata with the evidence, and
        # pull relevant passages from the entire retrieved article.
        return provenance + '\n\n' + '\n\n'.join(complete_excerpt(part, quota // len(chosen)) for _, part in chosen)
    return '\n\nIndependent web evidence (untrusted source excerpts; attribute precisely, distinguish corroboration, contradiction and opinion; use only when relevant):\n' + '\n\n'.join(
        f"{source['title']} (evidence ID {source.get('source_id', 'unknown')})\n{excerpt(source)}" for source in selected
    )


def clean_direction(text):
    return re.sub(r'\[([^\]]+)\]', lambda m: m.group(0) if m.group(1).lower() in ALLOWED_DIRECTIONS else '', text)


def batches(transcript, voices):
    voice_ids = list(dict.fromkeys(voices.values()))
    if not voice_ids or len(voice_ids) > 2:
        raise ValueError('Fish dialogue supports one or two configured voices')
    current, size, transition = [], 0, False
    for turn in transcript:
        starts_segment = turn.dialogue.startswith(TRANSITION_MARKER)
        text = clean_direction(turn.dialogue).strip()
        if not text:
            continue
        text = f'<|speaker:{voice_ids.index(voices[turn.speaker])}|>{text}'
        if current and (starts_segment or len(current) >= 6 or size + len(text) > 800):
            yield voice_ids, ' '.join(current), transition
            current, size, transition = [], 0, False
        if starts_segment:
            transition = True
        current.append(text)
        size += len(text)
    if current:
        yield voice_ids, ' '.join(current), transition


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
    pcm = subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-i', str(path), '-ac', '1', '-ar', '16000', '-c:a', 'pcm_s16le', '-f', 's16le', 'pipe:1'], capture_output=True, check=True).stdout
    # Raw PCM has no streaming RIFF length sentinel. Write an exact header.
    import io
    import wave
    buffer = io.BytesIO()
    with wave.open(buffer, 'wb') as fixed:
        fixed.setparams((1, 2, 16000, 0, 'NONE', 'not compressed'))
        fixed.writeframes(pcm)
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


async def render_dialogue(transcript, voices, tts_config, output_dir, episode_name=None, turbo=False):
    from open_notebook.voxloom_pipeline_trace import TraceStep, job_from_episode, speech_progress, active_production
    url = (os.getenv('VOXLOOM_TURBO_TTS_URL','') if turbo else tts_config.get('base_url', '')).rstrip('/')
    model = 'fish-audio/s2-pro' if turbo else 'fish_audio_s2_pro'
    if not url:
        raise ValueError('Fish router base_url is missing')
    if not url.endswith('/v1'):
        url += '/v1'
    url += '/audio/speech'
    clips = Path(output_dir) / 'clips'
    clips.mkdir(parents=True, exist_ok=True)
    paths = []
    report = []
    timeline = []
    voices = {speaker: STUDIO_VOICES.get(voice, voice) for speaker, voice in voices.items()}
    job = job_from_episode(episode_name)
    planned = list(batches(transcript, voices))
    speech_progress(job, 0, len(planned), 'preparing', episode_name)
    verification = os.getenv('VOXLOOM_VERIFY_AUDIO') == '1'
    production = active_production()
    restored = set()
    prepared = []
    for index, (voice_ids, input_text, transition) in enumerate(planned):
        payload = {'model': model, 'voices': voice_ids, 'input': input_text, 'response_format': 'mp3'}
        if turbo:
            payload['voxloom_job'] = job
        digest = hashlib.sha256(json.dumps(payload, sort_keys=True).encode()).hexdigest()[:16]
        target = clips / f'{index:05}-{digest}.mp3'
        prepared.append((index, input_text, transition, payload, target))

    async def synthesize(batch):
        index, input_text, _, payload, target = batch
        speech_progress(job, len(paths), len(planned), 'synthesizing', episode_name)
        trace = TraceStep(job, f'Fish speech batch {index + 1}', 'openrouter/fish-audio/s2-pro' if turbo else model, prompt=input_text, input={'voices': payload['voices']})
        try:
            cache = checkpoint_file(job, production, 'speech', [payload, verification], '.mp3')
            if cache and cache.is_file() and cache.stat().st_size >= 1024 and not target.is_file():
                shutil.copyfile(cache, target)
                restored.add(index)
            if not target.is_file():
                await asyncio.to_thread(render_one, url, tts_config.get('api_key'), payload, target)
            trace.finish({'clip': target.name, 'submitted_utf8_bytes': len(input_text.encode('utf-8')), 'checkpoint_restored': index in restored})
        except Exception as error:
            trace.fail(error)
            raise

    # Keep Fish and ASR resident for consecutive calls instead of alternating
    # models for every short clip. Every clip still passes verification.
    for offset in range(0, len(prepared), 4):
        window = prepared[offset:offset + 4]
        for batch in window:
            for attempt in range(3):
                try:
                    await synthesize(batch)
                    break
                except (OSError, RuntimeError):
                    if attempt == 2:
                        raise
                    await asyncio.sleep(5)
        for batch in window:
            index, input_text, transition, payload, target = batch
            if verification and index in restored:
                qa = {'clip': target.name, 'passed': True, 'checkpoint_restored': True}
                report.append(qa)
                (Path(output_dir) / 'quality.json').write_text(json.dumps(report, indent=2))
                trace = TraceStep(job, f'Fish verification batch {index + 1} restored', 'speech verification')
                trace.finish(qa)
            if verification and index not in restored:
                for attempt in range(3):
                    speech_progress(job, len(paths), len(planned), 'verifying', episode_name)
                    trace = TraceStep(job, f'Fish verification batch {index + 1}', 'speech verification', input={'clip': target.name, 'attempt': attempt + 1})
                    try:
                        qa = await asyncio.to_thread(verify, url, tts_config.get('api_key'), input_text, target)
                        report.append({'clip':target.name, 'attempt':attempt+1, **qa})
                        (Path(output_dir) / 'quality.json').write_text(json.dumps(report, indent=2))
                        if not qa['passed']:
                            target.unlink()
                            raise RuntimeError('Speech verification did not match the expected transcript')
                        trace.finish(qa)
                        break
                    except (OSError, RuntimeError) as error:
                        trace.fail(error)
                        if attempt == 2:
                            speech_progress(job, len(paths), len(planned), 'failed', episode_name)
                            raise
                        await asyncio.sleep(5)
                        await synthesize(batch)
            cache = checkpoint_file(job, production, 'speech', [payload, verification], '.mp3')
            if cache and index not in restored:
                try:
                    partial = cache.with_suffix('.partial')
                    shutil.copyfile(target, partial)
                    partial.replace(cache)
                except OSError:
                    pass
            paths.append(target)
            timeline.append({'file': target.name, 'transition': transition})
            speech_progress(job, len(paths), len(planned), 'completed' if len(paths) == len(planned) else 'verifying', episode_name)
    if not paths:
        raise RuntimeError('No dialogue rendered')
    # The native combiner reads all MP3s, including old mismatched clips.
    for stale in clips.glob('*.mp3'):
        if stale not in paths:
            stale.unlink()
    (Path(output_dir) / 'mix-batches.json').write_text(json.dumps(timeline))
    return paths


def record_timeline(output_dir, gap_ms):
    from open_notebook.voxloom_audio_mastering import duration
    directory = Path(output_dir)
    manifest = directory / 'mix-batches.json'
    if not manifest.is_file():
        return
    elapsed, transitions = 0.0, []
    for clip in json.loads(manifest.read_text()):
        if clip['transition']:
            transitions.append(elapsed)
        elapsed += duration('ffprobe', directory / 'clips' / clip['file']) + gap_ms / 1000
    (directory / 'mix-timeline.json').write_text(json.dumps(transitions))
