"""Render original comparison material through the deployed Fish router."""
import argparse
import importlib.util
import json
from pathlib import Path

from audio_mastering import master


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--router', default='http://127.0.0.1:8890/v1/audio/speech')
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--cue', type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    spec = importlib.util.spec_from_file_location('dialogue', Path(__file__).with_name('voxloom-notebook-dialogue.py'))
    dialogue = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(dialogue)

    conversation = (
        '<|speaker:0|>Wait, how can a tiny change make the whole experiment behave differently? '
        '<|speaker:1|>Imagine tuning a radio. A little movement can take you from static to a clear signal. '
        'The important thing is that the signal was already there. '
        '<|speaker:0|>So we should check whether we have improved the model or simply changed what we can observe? '
        '<|speaker:1|>Exactly. And to know which explanation holds up, we need an independent test.'
    )
    directed = conversation.replace('Wait,', '[genuinely surprised] Wait,').replace(
        'Imagine tuning', '[slows down to explain] Imagine tuning').replace(
        'So we should', '[thoughtfully] So we should').replace('Exactly.', '[with quiet conviction] Exactly.')
    narration = ('The rain had stopped. From the open window, the city seemed unusually still. '
                 'What would happen if the familiar routine changed? '
                 'Consider the smallest decision: a letter left unopened, a road taken early, a question asked aloud. '
                 'Each could lead to a different conclusion. The answer was nearer than anyone expected.')
    voiced_narration = narration.replace('What would', '[curiously] What would').replace(
        'Consider the', '[slows down to explain] Consider the').replace('The answer', '[thoughtfully] The answer')
    takes = [
        ('podcast-baseline', conversation, {'voices': ['af_heart', 'am_michael']}, False),
        ('podcast-v3', directed, {'voices': ['studio_host_a', 'studio_host_b']}, False),
        ('audiobook-baseline', narration, {'voice': 'af_heart'}, True),
        ('audiobook-v3', voiced_narration, {'voice': 'studio_narrator'}, True),
    ]
    report = []
    for name, text, voice, audiobook in takes:
        raw = args.output / f'{name}-dry.mp3'
        final = args.output / f'{name}.{"m4b" if audiobook else "mp3"}'
        payload = {'model': 'fish_audio_s2_pro', 'input': text, 'response_format': 'mp3', **voice}
        if not raw.is_file():
            dialogue.render_one(args.router, None, payload, raw)
        check = dialogue.verify(args.router, None, text, raw)
        if not check['passed']:
            raise RuntimeError(f'{name} speech verification failed: {check}')
        mixing = master('ffmpeg', 'ffprobe', raw, final,
                        cue=args.cue if name.endswith('-v3') else None, audiobook=audiobook)
        report.append({'take': name, **check, **mixing})
        (args.output / 'report.json').write_text(json.dumps(report, indent=2))
        print(name, check, mixing, flush=True)


if __name__ == '__main__':
    main()
