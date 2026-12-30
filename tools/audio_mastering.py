"""Shared CPU-only speech mastering and original cue mixing."""
import array
import json
import math
import subprocess
import tempfile
from pathlib import Path


RATE = 48000
CHANNELS = 2


def run(args):
    return subprocess.run(args, check=True, capture_output=True)


def duration(ffprobe, path):
    return float(run([ffprobe, '-v', 'error', '-show_entries', 'format=duration',
                      '-of', 'default=noprint_wrappers=1:nokey=1', str(path)]).stdout)


def measure(inputs, targets):
    result = run(inputs + ['-map', '0:a:0', '-af', targets + ':print_format=json', '-f', 'null', '-'])
    output = result.stderr.decode(errors='replace')
    return json.loads(output[output.rfind('{'):output.rfind('}') + 1])


def cue_events(length, cue_length, transitions, audiobook=False):
    """Position brief cues within existing speech time, preserving chapter offsets."""
    if length < 8 or cue_length < 1:
        return []
    opening = min(6 if audiobook else 8, cue_length, length / 4)
    closing = min(4 if audiobook else 6, cue_length, length / 4)
    events = [(0, 0, opening, 0.11 if audiobook else 0.24)]
    last_end = opening
    for when in sorted(set(transitions)):
        span = min(1.6 if audiobook else 2.5, cue_length)
        if when >= last_end + 30 and when + span < length - closing - 10:
            events.append((when, max(0, (cue_length - span) / 2), span, 0.10 if audiobook else 0.18))
            last_end = when + span
    events.append((length - closing, cue_length - closing, closing, 0.11 if audiobook else 0.24))
    return events


def music_track(ffmpeg, cue, events, length, output):
    """Stream sparse stereo cue audio and silence to a compact lossless track."""
    frame_bytes = CHANNELS * 4
    process = subprocess.Popen([ffmpeg, '-nostdin', '-v', 'error', '-y', '-f', 'f32le',
                                '-ar', str(RATE), '-ac', str(CHANNELS), '-i', 'pipe:0',
                                '-c:a', 'flac', str(output)], stdin=subprocess.PIPE, stderr=subprocess.PIPE)
    zeros = bytes(RATE * frame_bytes)
    position = 0

    def silence(frames):
        while frames > 0:
            count = min(frames, RATE)
            process.stdin.write(zeros[:count * frame_bytes])
            frames -= count

    try:
        for start, offset, seconds, gain in events:
            start_frame = round(start * RATE)
            silence(max(0, start_frame - position))
            data = run([ffmpeg, '-nostdin', '-v', 'error', '-ss', str(offset), '-i', str(cue),
                        '-t', str(seconds), '-ac', str(CHANNELS), '-ar', str(RATE),
                        '-f', 'f32le', 'pipe:1']).stdout
            samples = array.array('f')
            samples.frombytes(data)
            frames = len(samples) // CHANNELS
            fade = max(1, min(round(RATE * 0.45), frames // 3))
            for frame in range(frames):
                envelope = min(1, frame / fade, (frames - 1 - frame) / fade) * gain
                for channel in range(CHANNELS):
                    samples[frame * CHANNELS + channel] *= envelope
            process.stdin.write(samples.tobytes())
            position = start_frame + frames
        silence(max(0, round(length * RATE) - position))
        process.stdin.close()
        error = process.stderr.read()
        if process.wait():
            raise RuntimeError(f'Cue rendering failed: {error.decode(errors="replace")[-500:]}')
    except BaseException:
        process.kill()
        process.wait()
        raise


def master(ffmpeg, ffprobe, source, target, *, cue=None, transitions=(), audiobook=False):
    length = duration(ffprobe, source)
    loudness = -20 if audiobook else -16
    # Keep a little headroom for the lossy encoder's reconstructed peaks.
    true_peak = -3.5 if audiobook else -1.5
    events = cue_events(length, duration(ffprobe, cue), transitions, audiobook) if cue and Path(cue).is_file() else []
    channels = 2 if (not audiobook or events) else 1
    with tempfile.TemporaryDirectory(dir=Path(target).parent, prefix='.mastering-') as temporary:
        rendered = Path(temporary) / Path(target).name
        inputs = [ffmpeg, '-nostdin', '-v', 'info', '-y', '-i', str(source)]
        if events:
            bed = Path(temporary) / 'bed.flac'
            music_track(ffmpeg, cue, events, length, bed)
            premix = Path(temporary) / 'premix.flac'
            run(inputs + ['-i', str(bed), '-filter_complex',
                          '[0:a]aformat=sample_rates=48000:channel_layouts=stereo,asplit=2[voice][key];'
                          '[1:a][key]sidechaincompress=threshold=0.035:ratio=6:attack=15:release=250[ducked];'
                          '[voice][ducked]amix=inputs=2:duration=first:normalize=0[out]',
                          '-map', '[out]', '-c:a', 'flac', str(premix)])
            inputs = [ffmpeg, '-nostdin', '-v', 'info', '-y', '-i', str(premix), '-i', str(source)]
        targets = f'loudnorm=I={loudness}:TP={true_peak}:LRA=11'
        measured = measure(inputs, targets)
        keys = {'I': 'input_i', 'TP': 'input_tp', 'LRA': 'input_lra', 'thresh': 'input_thresh', 'offset': 'target_offset'}
        if not all(math.isfinite(float(measured[value])) for value in keys.values()):
            raise ValueError('Cannot master silent or invalid speech')
        filters = targets + ':linear=true:' + ':'.join(
            f'{"target_offset" if key == "offset" else "measured_" + key}={measured[value]}'
            for key, value in keys.items())
        # FFmpeg names the offset option simply "offset".
        filters = filters.replace(':target_offset=', ':offset=')
        command = inputs + ['-map', '0:a:0', '-af', filters, '-ar', str(RATE), '-ac', str(channels)]
        if audiobook:
            metadata_input = '1' if events else '0'
            command += ['-map_metadata', metadata_input, '-map_chapters', metadata_input,
                        '-c:a', 'aac', '-b:a', '128k' if channels == 2 else '96k']
        else:
            command += ['-c:a', 'libmp3lame', '-b:a', '160k']
        run(command + [str(rendered)])
        if abs(duration(ffprobe, rendered) - length) > 0.25:
            raise ValueError('Mastering changed the duration of the spoken recording')
        actual = measure([ffmpeg, '-nostdin', '-v', 'info', '-i', str(rendered)], targets)
        integrated, peak = float(actual['input_i']), float(actual['input_tp'])
        if not math.isfinite(integrated) or abs(integrated - loudness) > 2 or peak > (-3 if audiobook else -1):
            raise ValueError(f'Mastered audio outside delivery limits: {integrated} LUFS, {peak} dBTP')
        rendered.replace(target)
    return {'music': bool(events), 'cue_count': len(events), 'target_lufs': loudness,
            'target_true_peak': true_peak, 'measured_lufs': integrated, 'measured_true_peak': peak}
