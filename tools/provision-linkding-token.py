"""Provision a dedicated Linkding API token for Voxloom's server-side bookmark form."""
import os
from pathlib import Path
from django.contrib.auth.models import User
from bookmarks.models import ApiToken

owner = os.environ.get("VOXLOOM_LINKDING_OWNER", "")
users = User.objects.filter(is_active=True)
user = users.filter(username=owner).first() if owner else None
if user is None:
    candidates = list(users[:2])
    if len(candidates) != 1:
        raise RuntimeError("Select a Linkding bookmark owner in the Voxloom configuration")
    user = candidates[0]
token = ApiToken.objects.filter(user=user, name="Voxloom").order_by("id").first()
if token is None:
    token = ApiToken.objects.create(user=user, name="Voxloom")
path = Path(os.environ["VOXLOOM_LINKDING_TOKEN_FILE"])
temporary = path.with_suffix(".partial")
temporary.write_text(token.key, encoding="utf-8")
temporary.chmod(0o640)
temporary.replace(path)
print("Provisioned Voxloom's Linkding bookmark credential")
