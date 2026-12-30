"""Read Linkding's saved URLs via its own Django environment."""
import json
import os
from pathlib import Path
from bookmarks.models import Bookmark
from django.contrib.auth.models import User

output = Path(os.environ["VOXLOOM_LINKDING_EXPORT"])
output.mkdir(parents=True, exist_ok=True)
owner = os.environ.get("VOXLOOM_LINKDING_OWNER", "")
users = User.objects.filter(is_active=True)
user = users.filter(username=owner).first() if owner else None
if user is None:
    candidates = list(users[:2])
    if len(candidates) != 1 or owner:
        raise RuntimeError("Select an active Linkding bookmark owner")
    user = candidates[0]
bookmarks = [
    {"id": bookmark.pk, "title": " ".join(bookmark.resolved_title.split())[:500], "url": bookmark.url,
     "tags": sorted(tag.name for tag in bookmark.tags.all()), "archived": bookmark.is_archived}
    for bookmark in Bookmark.objects.filter(owner=user).prefetch_related("tags").order_by("date_added", "id").iterator(chunk_size=100)
]
temporary = output / "bookmarks.json.partial"
temporary.write_text(json.dumps(bookmarks, ensure_ascii=False), encoding="utf-8")
temporary.replace(output / "bookmarks.json")
print(f"Linkding catalogue: {len(bookmarks)} saved URLs")
