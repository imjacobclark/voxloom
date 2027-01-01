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


replace('from langchain_core.runnables import RunnableConfig', 'from langchain_core.runnables import RunnableConfig\nfrom langchain_core.exceptions import OutputParserException')
replace('async def generate_outline_node(state:', '''async def _parse_native(model, parser, prompt, native, episode_name, stage):
    from open_notebook.voxloom_pipeline_trace import TraceStep, job_from_episode, model_identity, active_production
    if native and stage == "Podcast outline":
        from open_notebook.voxloom_dialogue import WORD_LIMITS
        maximum = WORD_LIMITS.get(active_production().get("format"), WORD_LIMITS["deep_dive"])
        prompt += f"\\nPlan an episode of at most {maximum} spoken words. Each outline segment should identify distinct substantive points in two or three sentences. Open with the subject, not the capture process. Do not allocate a segment to repeating source limitations or recapping prior segments."
    for attempt in range(3 if native else 1):
        trace = TraceStep(job_from_episode(episode_name) if native else None, stage, model_identity(model), prompt=prompt)
        content = None
        try:
            result = await model.ainvoke(prompt)
            content = clean_thinking_content(extract_text_content(result.content))
            parsed = parser.invoke(content)
            trace.finish(content)
            return parsed
        except OutputParserException as error:
            trace.fail(error, content)
            if not native or attempt == 2:
                raise
            logger.warning("Podcast model returned invalid JSON; retrying this step")
            prompt += "\\nReturn only the requested JSON object. Keep each response concise enough to finish within the output limit."
        except Exception as error:
            trace.fail(error)
            raise


async def generate_outline_node(state:''')
replace('        result = await outline_model.ainvoke(prompt_text)\n        content = extract_text_content(result.content)\n        content = clean_thinking_content(content)\n        return outline_parser.invoke(content)', '        return await _parse_native(outline_model, outline_parser, prompt_text, "VOXLOOM_NATIVE_PRODUCTION" in state["briefing"], state["episode_name"], "Podcast outline")')
replace('        result = await transcript_model.ainvoke(prompt_text)\n        content = extract_text_content(result.content)\n        content = clean_thinking_content(content)\n        return validated_transcript_parser.invoke(content)', '        return await _parse_native(transcript_model, validated_transcript_parser, prompt_text, "VOXLOOM_NATIVE_PRODUCTION" in state["briefing"], state["episode_name"], "Podcast transcript review" if "Review this draft" in prompt_text else "Podcast transcript")')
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
replace('            "transcript": transcript,', '            "transcript": transcript[-12:] if "VOXLOOM_NATIVE_PRODUCTION" in state["briefing"] else transcript,')
replace('        result = await _invoke_and_parse(transcript_prompt_rendered)\n        transcript.extend(result.transcript)', '''        if "VOXLOOM_NATIVE_PRODUCTION" in state["briefing"]:
            from open_notebook.voxloom_dialogue import DIRECTION_GUIDANCE, segment_word_limit, spoken_words
            from open_notebook.voxloom_pipeline_trace import active_production
            limit = segment_word_limit(active_production().get("format"), len(outline.segments), i)
            transcript_prompt_rendered += "\\n" + DIRECTION_GUIDANCE + f" Follow the source chapter order. This segment has a maximum of {limit} spoken words including both hosts. Keep the conversation focused on substantive insights, concrete examples and one concise statement of any material uncertainty. Explain necessary terms; remove empty agreement, repetitive caveats and discussion of how the source was captured."
        result = await _invoke_and_parse(transcript_prompt_rendered)
        if "VOXLOOM_NATIVE_PRODUCTION" in state["briefing"]:
            draft = result.model_dump_json()
            result = await _invoke_and_parse(transcript_prompt_rendered + "\\nReview this draft against the supplied research, remove unsupported claims, repeated disclaimers, filler and overlapping material, improve transitions, preserve natural reactions and expressive cues where appropriate, correct mistakes and return the revised transcript in the original JSON format. Stay within the segment word limit: " + draft)
            if spoken_words(result.transcript) > limit:
                compressed = await _invoke_and_parse(transcript_prompt_rendered + f"\\nThe reviewed script exceeds the {limit}-word budget. Compress it to at most {limit} spoken words, retaining the key facts, relevant counterargument and any essential caveat. Return the original JSON format: " + result.model_dump_json())
                if spoken_words(compressed.transcript) < spoken_words(result.transcript):
                    result = compressed
            if i > 0 and result.transcript:
                from open_notebook.voxloom_dialogue import TRANSITION_MARKER
                first = result.transcript[0]
                result.transcript[0] = first.model_copy(update={"dialogue": TRANSITION_MARKER + " " + first.dialogue})
        transcript.extend(result.transcript)''')
replace('    # Build retry decorator from configurable settings\n    configurable = config.get("configurable", {})\n    retry_cfg = get_retry_config(configurable)\n    tts_retry', '''    if tts_model == "fish_audio_s2_pro" and "VOXLOOM_NATIVE_PRODUCTION" in state["briefing"]:
        from open_notebook.voxloom_dialogue import render_dialogue
        return {"audio_clips": await render_dialogue(transcript, voices, tts_config, output_dir, state["episode_name"], turbo="VOXLOOM_TURBO_PRODUCTION" in state["briefing"])}

    # Build retry decorator from configurable settings
    configurable = config.get("configurable", {})
    retry_cfg = get_retry_config(configurable)
    tts_retry''')
replace('    validate_audio_gap_ms(gap_ms)\n\n    # Combine audio files', '''    validate_audio_gap_ms(gap_ms)
    if "VOXLOOM_NATIVE_PRODUCTION" in state["briefing"]:
        from open_notebook.voxloom_dialogue import record_timeline
        record_timeline(state["output_dir"], gap_ms)

    # Combine audio files''')
target = output / 'podcast_creator/nodes.py'
target.parent.mkdir(parents=True, exist_ok=True)
target.write_text(nodes)
