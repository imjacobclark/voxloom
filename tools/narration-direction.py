"""Group normalized narration and choose delivery without changing its words."""
import re


def group_passages(sentences, limit=520):
    passages = []
    current = ''
    for sentence in sentences:
        sentence = sentence.strip()
        if not sentence:
            continue
        joined = ' '.join(filter(None, (current, sentence)))
        if current and len(joined.encode('utf-8')) > limit:
            passages.append(current)
            current = sentence
        else:
            current = joined
    if current:
        passages.append(current)
    return passages


def direct_narration(text):
    """Apply sparse contextual cues after ebook2audiobook's text normalization."""
    beginning = text.lstrip().casefold()
    if re.match(r'^(however|nevertheless|yet|although|but)\b', beginning):
        return '[thoughtfully] ' + text
    if re.match(r'^(for example|consider|imagine|suppose|in other words)\b', beginning):
        return '[slows down to explain] ' + text
    if re.match(r'^(why|how|what|when|where|who|could|would|can|is|are|does|do)\b', beginning) and '?' in text:
        return '[curiously] ' + text
    return text
