"""Build a small, version-pinned overlay for the native Open Notebook API and worker.

Every replacement is checked against the upstream source. A new upstream version
must be reviewed instead of silently shipping an incomplete extension.
"""
import sys
from pathlib import Path


source, output = map(Path, sys.argv[1:3])


def edit(path, replacements):
    original = (source / path).read_text()
    for old, new in replacements:
        if original.count(old) != 1:
            raise ValueError(f'Expected exactly one match in {path}: {old[:100]}')
        original = original.replace(old, new, 1)
    target = output / path
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(original)


def new_file(path, content):
    target = output / path
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(content)


edit('open_notebook/domain/notebook.py', [
    ('    description: str\n    archived:', '    description: str\n    voxloom_identity: Optional[str] = None\n    archived:'),
    ('    last_viewed_at: Optional[datetime] = None\n    command:', '    last_viewed_at: Optional[datetime] = None\n    embedding_command_id: Optional[str] = None\n    command:'),
    ('            command_id_str = str(command_id)\n            logger.info(\n                f"Embed source job submitted', '            command_id_str = str(command_id)\n            await repo_query("UPDATE $id SET embedding_command_id = $command", {"id": ensure_record_id(self.id), "command": command_id_str})\n            self.embedding_command_id = command_id_str\n            logger.info(\n                f"Embed source job submitted'),
])
edit('api/models.py', [
    ('class TransformationExecuteRequest(BaseModel):', 'class TransformationExecuteRequest(BaseModel):\n    voxloom_trace_job: Optional[str] = None\n    voxloom_trace_stage: Optional[str] = None'),
    ('class NotebookCreate(BaseModel):', 'class NotebookCreate(BaseModel):\n    voxloom_identity: Optional[str] = None'),
    ('class NotebookUpdate(BaseModel):', 'class NotebookUpdate(BaseModel):\n    voxloom_identity: Optional[str] = None'),
    ('class NotebookResponse(BaseModel):', 'class NotebookResponse(BaseModel):\n    voxloom_identity: Optional[str] = None'),
    ('class SourceResponse(BaseModel):\n    id: str', 'class SourceResponse(BaseModel):\n    embedding_command_id: Optional[str] = None\n    embedding_status: Optional[str] = None\n    id: str'),
])
edit('api/routers/transformations.py', [
    ('config=dict(configurable={"model_id": model_id}),', 'config=dict(configurable={"model_id": model_id, "voxloom_trace_job": execute_request.voxloom_trace_job, "voxloom_trace_stage": execute_request.voxloom_trace_stage}),'),
])
edit('open_notebook/graphs/transformation.py', [
    ('    transformation: Transformation = state["transformation"]\n\n    try:', '    transformation: Transformation = state["transformation"]\n    trace = None\n\n    try:'),
    ('        response = await chain.ainvoke(payload)', '''        from open_notebook.voxloom_pipeline_trace import TraceStep, model_identity, model_output
        trace = TraceStep(config.get("configurable", {}).get("voxloom_trace_job"), config.get("configurable", {}).get("voxloom_trace_stage") or transformation.title,
                          config.get("configurable", {}).get("model_id") or model_identity(chain), prompt=[{"role":"system","content":system_prompt}, {"role":"user","content":content_str}])
        response = await chain.ainvoke(payload)'''),
    ('        return {\n            "output": cleaned_content,', '        if trace: trace.finish(model_output(response, cleaned_content))\n        return {\n            "output": cleaned_content,'),
    ('    except OpenNotebookError:\n        raise\n    except Exception as e:', '    except OpenNotebookError as e:\n        if trace: trace.fail(e)\n        raise\n    except Exception as e:\n        if trace: trace.fail(e)'),
])
edit('api/routers/notebooks.py', [
    ('                description=nb.get("description", ""),\n                archived=nb.get("archived", False),\n                created=str(nb.get("created", "")),\n                updated=str(nb.get("updated", "")),\n                source_count=nb.get("source_count", 0),\n                note_count=nb.get("note_count", 0),\n            )\n            for nb in result', '                description=nb.get("description", ""),\n                voxloom_identity=nb.get("voxloom_identity"),\n                archived=nb.get("archived", False),\n                created=str(nb.get("created", "")),\n                updated=str(nb.get("updated", "")),\n                source_count=nb.get("source_count", 0),\n                note_count=nb.get("note_count", 0),\n            )\n            for nb in result'),
    ('            name=notebook.name,\n            description=notebook.description,\n        )', '            name=notebook.name,\n            description=notebook.description,\n            voxloom_identity=notebook.voxloom_identity,\n        )'),
    ('            description=nb.get("description", ""),\n            archived=nb.get("archived", False),', '            description=nb.get("description", ""),\n            voxloom_identity=nb.get("voxloom_identity"),\n            archived=nb.get("archived", False),'),
    ('            description=new_notebook.description,', '            description=new_notebook.description,\n            voxloom_identity=new_notebook.voxloom_identity,'),
    ('        if notebook_update.archived is not None:', '        if notebook_update.voxloom_identity is not None:\n            notebook.voxloom_identity = notebook_update.voxloom_identity\n        if notebook_update.archived is not None:'),
])
edit('api/routers/sources.py', [
    ('        # Get associated notebooks\n        notebooks_query = await repo_query(', '''        from open_notebook.voxloom_production import embedding_status
        embed_state = await embedding_status(source.embedding_command_id)

        # Get associated notebooks
        notebooks_query = await repo_query('''),
    ('            processing_info=processing_info,\n            # Notebook associations', '            processing_info=processing_info,\n            embedding_command_id=source.embedding_command_id,\n            embedding_status=embed_state,\n            # Notebook associations'),
])
edit('open_notebook/database/async_migrate.py', [
    ('            AsyncMigration.from_file("open_notebook/database/migrations/28.surrealql"),', '            AsyncMigration.from_file("open_notebook/database/migrations/28.surrealql"),\n            AsyncMigration.from_file("open_notebook/database/migrations/29.surrealql"),\n            AsyncMigration.from_file("open_notebook/database/migrations/30.surrealql"),\n            AsyncMigration.from_file("open_notebook/database/migrations/31.surrealql"),'),
    ('                "open_notebook/database/migrations/28_down.surrealql"\n            ),', '                "open_notebook/database/migrations/28_down.surrealql"\n            ),\n            AsyncMigration.from_file("open_notebook/database/migrations/29_down.surrealql"),\n            AsyncMigration.from_file("open_notebook/database/migrations/30_down.surrealql"),\n            AsyncMigration.from_file("open_notebook/database/migrations/31_down.surrealql"),'),
])
new_file('open_notebook/database/migrations/30.surrealql', '''DEFINE FIELD IF NOT EXISTS embedding_command_id ON TABLE source TYPE option<string>;
DEFINE FIELD IF NOT EXISTS production ON TABLE episode FLEXIBLE TYPE option<object>;
''')
new_file('open_notebook/database/migrations/30_down.surrealql', '''REMOVE FIELD IF EXISTS embedding_command_id ON TABLE source;
REMOVE FIELD IF EXISTS production ON TABLE episode;
''')
new_file('open_notebook/database/migrations/31.surrealql', 'DEFINE FIELD IF NOT EXISTS voxloom_identity ON TABLE notebook TYPE option<string>;\n')
new_file('open_notebook/database/migrations/31_down.surrealql', 'REMOVE FIELD IF EXISTS voxloom_identity ON TABLE notebook;\n')
edit('api/podcast_service.py', [
    ('    briefing_suffix: Optional[str] = None\n\n\nclass PodcastGenerationResponse', '    briefing_suffix: Optional[str] = None\n    production: Optional[Dict[str, Any]] = None\n\n\nclass PodcastGenerationResponse'),
    ('        briefing_suffix: Optional[str] = None,\n    ) -> str:', '        briefing_suffix: Optional[str] = None,\n        production: Optional[Dict[str, Any]] = None,\n    ) -> str:'),
    ('            # Validate episode profile exists', '''            if production is not None:
                from open_notebook.voxloom_production import prepare_production
                episode_profile_name, speaker_profile_name, content, production = await prepare_production(
                    notebook_id, episode_profile_name, speaker_profile_name, production, content
                )
            # Validate episode profile exists'''),
    ('                "briefing_suffix": briefing_suffix,', '                "briefing_suffix": briefing_suffix,\n                "production": production,'),
])
edit('open_notebook/podcasts/models.py', [
    ('    content: str = Field(..., description="Source content")', '    content: str = Field(..., description="Source content")\n    production: Optional[Dict[str, Any]] = None'),
])
edit('commands/podcast_commands.py', [
    ('from typing import Optional', 'from typing import Any, Dict, Optional'),
    ('    briefing_suffix: Optional[str] = None\n\n\nclass PodcastGenerationOutput', '    briefing_suffix: Optional[str] = None\n    production: Optional[Dict[str, Any]] = None\n\n\nclass PodcastGenerationOutput'),
    ('            content=input_data.content,\n            audio_file=None,', '            content=input_data.content,\n            production=input_data.production,\n            audio_file=None,'),
    ('        output_dir.mkdir(parents=True, exist_ok=True)\n', '        output_dir.mkdir(parents=True, exist_ok=True)\n        if input_data.production:\n            episode.production = {**input_data.production, "output_directory": episode_dir_name}\n            await episode.save()\n'),
    ('''        result = await create_podcast(
            content=input_data.content,
            briefing=briefing,
            episode_name=episode_dir_name,
            output_dir=str(output_dir),
            speaker_config=speaker_profile.name,
            episode_profile=episode_profile.name,
        )''', '''        from open_notebook.voxloom_pipeline_trace import production_context
        with production_context(input_data.production):
            result = await create_podcast(
                content=input_data.content,
                briefing=briefing,
                episode_name=episode_dir_name,
                output_dir=str(output_dir),
                speaker_config=speaker_profile.name,
                episode_profile=episode_profile.name,
            )'''),
    ('        raw_audio_path = result.get("final_output_file_path") if result else None', '''        raw_audio_path = result.get("final_output_file_path") if result else None
        if input_data.production and raw_audio_path and not str(raw_audio_path).startswith("ERROR:"):
            from open_notebook.voxloom_production import finish_audio
            raw_audio_path = await finish_audio(raw_audio_path, result, input_data.production, output_dir)'''),
    ('        await episode.save()\n\n        if audio_error:', '''        await episode.save()
        if input_data.production and not audio_error and audio_file_rel:
            from open_notebook.voxloom_production import register_episode_note
            await register_episode_note(episode)

        if audio_error:'''),
])
edit('api/routers/podcasts.py', [
    ('    briefing: str\n    audio_file:', '    briefing: str\n    production: Optional[dict] = None\n    audio_file:'),
    ('            briefing_suffix=request.briefing_suffix,', '            briefing_suffix=request.briefing_suffix,\n            production=request.production,'),
    ('                    briefing=episode.briefing,', '                    briefing=episode.briefing,\n                    production=episode.production,'),
    ('            briefing=episode.briefing,\n            audio_file=', '            briefing=episode.briefing,\n            production=episode.production,\n            audio_file='),
    ('            episode_name=episode_name,\n            content=content,\n        )', '            episode_name=episode_name,\n            content=content,\n            notebook_id=episode.production.get("notebook_id") if episode.production else None,\n            production=episode.production,\n        )'),
])
with (output / 'api/routers/podcasts.py').open('a') as target:
    target.write('''

from fastapi import Header

@router.post("/voxloom/reset")
async def reset_voxloom_production(request: dict, x_voxloom_reset_token: str = Header(default="")):
    from open_notebook.voxloom_reset import reset
    return await reset(request, x_voxloom_reset_token)
''')
