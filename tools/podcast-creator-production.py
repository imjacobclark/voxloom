"""Patch the pinned podcast-creator workflow without replacing its native graph."""
import sys
from pathlib import Path

source, output = map(Path, sys.argv[1:3])
nodes = (source / 'podcast_creator/nodes.py').read_text()


def replace(old, new):
    global nodes
    if nodes.count(old) != 1:
        raise ValueError(f'Unexpected podcast-creator source: {old[:80]}')
    nodes = nodes.replace(old, new, 1)


replace('    outline_prompt = get_outline_prompter()\n    outline_prompt_text', '''    context = state["content"]
    if "VOXLOOM_NATIVE_PRODUCTION" in state["briefing"]:
        from open_notebook.voxloom_dialogue import chapter_context
        context = chapter_context(context, state["num_segments"])
    outline_prompt = get_outline_prompter()
    outline_prompt_text''')
replace('            "num_segments": state["num_segments"],\n            "context": state["content"],', '            "num_segments": state["num_segments"],\n            "context": context,')
replace('        data = {\n            "briefing": state["briefing"],', '''        context = state["content"]
        if "VOXLOOM_NATIVE_PRODUCTION" in state["briefing"]:
            from open_notebook.voxloom_dialogue import chapter_context
            context = chapter_context(context, len(outline.segments), i)
        data = {
            "briefing": state["briefing"],''')
replace('            "outline": outline,\n            "context": state["content"],', '            "outline": outline,\n            "context": context,')
replace('        result = await _invoke_and_parse(transcript_prompt_rendered)\n        transcript.extend(result.transcript)', '''        if "VOXLOOM_NATIVE_PRODUCTION" in state["briefing"]:
            transcript_prompt_rendered += "\\nUse natural, varied turns and concrete examples. Optional delivery directions are [short pause], [emphasis], [thoughtfully], [chuckle]; never spell out a direction in spoken text. Follow the source chapter order."
        result = await _invoke_and_parse(transcript_prompt_rendered)
        if "VOXLOOM_NATIVE_PRODUCTION" in state["briefing"]:
            draft = result.model_dump_json()
            result = await _invoke_and_parse(transcript_prompt_rendered + "\\nReview this draft against the supplied research, remove unsupported claims, improve transitions, correct mistakes and return the revised transcript in the original JSON format: " + draft)
        transcript.extend(result.transcript)''')
replace('    # Build retry decorator from configurable settings\n    configurable = config.get("configurable", {})\n    retry_cfg = get_retry_config(configurable)\n    tts_retry', '''    if tts_model == "fish_audio_s2_pro" and "VOXLOOM_NATIVE_PRODUCTION" in state["briefing"]:
        from open_notebook.voxloom_dialogue import render_dialogue
        return {"audio_clips": await render_dialogue(transcript, voices, tts_config, output_dir)}

    # Build retry decorator from configurable settings
    configurable = config.get("configurable", {})
    retry_cfg = get_retry_config(configurable)
    tts_retry''')
target = output / 'podcast_creator/nodes.py'
target.parent.mkdir(parents=True, exist_ok=True)
target.write_text(nodes)
