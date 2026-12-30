"""Cancel only Voxloom-created Notebook work before removing its managed sources."""
import hmac
import json
import os
import re
import shutil
import signal
from pathlib import Path

from fastapi import HTTPException
from open_notebook.database.repository import db_connection, ensure_record_id
from open_notebook.podcasts.audio_paths import podcasts_root

UUID = r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}"
EPISODE = re.compile(r"voxloom-" + UUID + r"(?:-\d+)?$")


async def reset(request, token):
    key = Path('/app/voxloom-reset-auth/key')
    if not token or not key.is_file() or len(key.read_text().strip()) < 64 or not hmac.compare_digest(key.read_text().strip(), token):
        raise HTTPException(403, 'Invalid Voxloom reset credential')
    source_ids = set(request.get('sources', []))
    note_ids = set(request.get('notes', []))
    jobs = set(request['jobs']) if 'jobs' in request else None
    if jobs is not None and any(not re.fullmatch(UUID, job) for job in jobs):
        raise HTTPException(400, 'Invalid Voxloom job scope')
    def selected_episode(name):
        return bool(EPISODE.fullmatch(name or '')) and (jobs is None or name[8:44] in jobs)
    workers = []
    for proc in Path('/proc').iterdir():
        if not proc.name.isdigit():
            continue
        try:
            args = (proc / 'cmdline').read_bytes().split(b'\0')
        except OSError:
            continue
        if len(args) > 1 and args[1] == b'/app/.venv/bin/surreal-commands-worker':
            workers.append(int(proc.name))
    if not workers:
        raise HTTPException(503, 'Notebook worker is not ready')
    frozen = []
    kill = False
    try:
        for pid in workers:
            os.kill(pid, signal.SIGSTOP)
            frozen.append(pid)
        async with db_connection() as db:
            commands = await db.query('SELECT id, app, name, status, args.episode_name AS episode_name, args.source_id AS source_id, args.note_id AS note_id FROM command')
            matching = [row for row in commands if row.get('app') == 'open_notebook' and (
                (row.get('name') == 'generate_podcast' and selected_episode(row.get('episode_name'))) or
                (row.get('name') in ('process_source', 'embed_source', 'run_transformation') and str(row.get('source_id')) in source_ids) or
                (row.get('name') == 'embed_note' and str(row.get('note_id')) in note_ids))]
            kill = any(row.get('status') == 'running' for row in matching)
            if kill and any(row.get('status') == 'running' and row not in matching for row in commands):
                kill = False
                raise HTTPException(409, 'An unrelated Notebook command is active; retry the reset after it finishes')
            for source_id in source_ids:
                result = await db.query('UPDATE $id UNSET command, embedding_command_id', {'id': ensure_record_id(source_id)})
                if isinstance(result, str):
                    raise RuntimeError(result)
            for row in matching:
                await db.delete(row['id'])
            episodes = await db.query('SELECT id, name, audio_file, production FROM episode')
            for episode in episodes:
                if not selected_episode(episode.get('name')):
                    continue
                audio = episode.get('audio_file') or ''
                match = re.match(r'episodes/(' + UUID + r')/', audio)
                # Current production stores its output directory in provenance
                # before synthesis, including unfinished episodes.
                directory = (episode.get('production') or {}).get('output_directory') or (match[1] if match else '')
                if re.fullmatch(UUID, directory):
                    path = podcasts_root() / 'episodes' / directory
                    if path.is_dir() and not path.is_symlink():
                        shutil.rmtree(path)
                await db.delete(episode['id'])
            return {'commands': len(matching)}
    finally:
        for pid in frozen:
            try:
                os.kill(pid, signal.SIGKILL if kill else signal.SIGCONT)
            except ProcessLookupError:
                pass
