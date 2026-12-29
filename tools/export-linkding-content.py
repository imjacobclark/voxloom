"""Read Linkding's saved URLs via its own Django environment."""
import json
import os
from pathlib import Path
from bookmarks.models import Bookmark

output = Path(os.environ["VOXLOOM_LINKDING_EXPORT"])
output.mkdir(parents=True, exist_ok=True)
bookmarks = [
    {"id": bookmark.pk, "title": " ".join(bookmark.resolved_title.split())[:500], "url": bookmark.url}
    for bookmark in Bookmark.objects.all().order_by("date_added", "id").iterator()
]
temporary = output / "bookmarks.json.partial"
temporary.write_text(json.dumps(bookmarks, ensure_ascii=False), encoding="utf-8")
temporary.replace(output / "bookmarks.json")
print(f"Linkding catalogue: {len(bookmarks)} saved URLs")
