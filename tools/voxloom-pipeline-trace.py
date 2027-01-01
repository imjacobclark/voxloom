"""Record actual native Notebook invocations in the Voxloom trace directory."""
import json
import os
import re
import uuid
from contextlib import contextmanager
from contextvars import ContextVar
from datetime import datetime, timezone
from pathlib import Path

_production = ContextVar('voxloom_production', default=None)


@contextmanager
def production_context(production):
    token = _production.set(production)
    try:
        yield
    finally:
        _production.reset(token)


def active_production():
    return _production.get() or {}


def timestamp():
    return datetime.now(timezone.utc).isoformat()


def job_from_episode(name):
    job = active_production().get('trace_job')
    if job:
        try:
            if str(uuid.UUID(job)) == job:
                return job
        except (ValueError, TypeError, AttributeError):
            pass
    match = re.fullmatch(r'voxloom-([0-9a-f-]{36})(?:-\d+)?', name or '')
    return match.group(1) if match else None


def speech_progress(job, completed, total, phase, episode=None):
    root = os.getenv('VOXLOOM_TRACE_DIR')
    if not root or not job or not total:
        return
    try:
        if str(uuid.UUID(job)) != job:
            return
        directory = Path(root) / job
        if not directory.is_dir() or directory.is_symlink():
            return
        path = directory / 'speech-progress'
        partial = directory / 'speech-progress.partial'
        partial.write_text(json.dumps({'completed': completed, 'total': total, 'percent': round(100 * completed / total, 1), 'phase': phase, 'episode': episode}))
        partial.replace(path)
    except (OSError, ValueError, TypeError, AttributeError):
        pass


def model_identity(model):
    name = next((getattr(model, key) for key in ('model', 'model_name', 'model_id') if isinstance(getattr(model, key, None), str)), None)
    provider = getattr(model, 'provider', None) or type(model).__module__.split('.')[0].removeprefix('langchain_')
    return f'{provider}/{name}' if name else provider


def model_output(response, output):
    """Keep provider-reported usage with the inspectable result when available."""
    usage = getattr(response, 'usage_metadata', None) or {}
    metadata = getattr(response, 'response_metadata', None) or {}
    provider_usage = metadata.get('token_usage') or metadata.get('usage') or {}
    if not isinstance(usage, dict):
        usage = {}
    if not isinstance(provider_usage, dict):
        provider_usage = {}
    measured = {key: value for key, value in {**provider_usage, **usage}.items()
                if key in {'input_tokens', 'output_tokens', 'total_tokens', 'prompt_tokens',
                           'completion_tokens', 'cost'} and isinstance(value, (int, float))}
    return {'response': output, 'reported_usage': measured} if measured else output


class TraceStep:
    def __init__(self, job, stage, model=None, prompt=None, input=None):
        self.path = None
        root = os.getenv('VOXLOOM_TRACE_DIR')
        if not root or not job:
            return
        try:
            if str(uuid.UUID(job)) != job:
                return
        except (ValueError, TypeError):
            return
        directory = Path(root) / job
        if not directory.is_dir() or directory.is_symlink():
            return
        step = str(uuid.uuid4())
        self.path = directory / f'{step}.json'
        self.value = {'id': step, 'stage': stage, 'model': model, 'prompt': prompt,
                      'input': input, 'status': 'running', 'started_at': timestamp()}
        self.persist()

    def persist(self):
        if not self.path:
            return
        try:
            partial = self.path.with_suffix('.partial')
            partial.write_text(json.dumps(self.value, ensure_ascii=False))
            partial.replace(self.path)
        except OSError:
            # Trace persistence must not interrupt generation.
            pass

    def finish(self, output):
        if self.path:
            self.value.update(status='completed', output=output, finished_at=timestamp())
            self.persist()

    def fail(self, error, output=None):
        if self.path:
            self.value.update(status='failed', error=type(error).__name__, finished_at=timestamp())
            if output is not None:
                self.value['output'] = output
            self.persist()
