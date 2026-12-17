"""Submit a stable MSIX update, preserving the existing Store listing."""
import json
import os
import pathlib
import urllib.parse
import urllib.request
import zipfile
import hashlib

ROOT = pathlib.Path("artifacts/release")
BASE = "https://manage.devcenter.microsoft.com/v1.0/my/applications/9P9F67J3Q5H8"

def request(url, method="GET", data=None, headers=None):
    with urllib.request.urlopen(urllib.request.Request(url, data=data, headers=headers or {}, method=method), timeout=300) as response:
        return response.read()

form = urllib.parse.urlencode(dict(grant_type="client_credentials", client_id=os.environ["CLIENT"], client_secret=os.environ["SECRET"], resource="https://manage.devcenter.microsoft.com")).encode()
token = json.loads(request("https://login.microsoftonline.com/" + os.environ["TENANT"] + "/oauth2/token", "POST", form))["access_token"]
print("::add-mask::" + token, flush=True)
headers = {"Authorization": "Bearer " + token, "Content-Type": "application/json"}

def api(path="", method="GET", payload=None):
    raw = request(BASE + path, method, json.dumps(payload).encode() if payload is not None else (b"" if method == "POST" else None), headers)
    return json.loads(raw) if raw else {}

packages = sorted(ROOT.glob("*.msix"))
if len(packages) != 2:
    raise RuntimeError("Expected exactly two MSIX packages")
checksums = dict((line.split(maxsplit=1)[1].lstrip("*"), line.split()[0].lower()) for line in (ROOT / "checksums.txt").read_text().splitlines() if line.strip())
for package in packages:
    if hashlib.sha256(package.read_bytes()).hexdigest() != checksums.get(package.name):
        raise RuntimeError("MSIX checksum mismatch")
app = api()
if app.get("pendingApplicationSubmission", {}).get("id") if app.get("pendingApplicationSubmission") else False:
    raise RuntimeError("Pending submission exists; refusing to overwrite")
if not app.get("lastPublishedApplicationSubmission"):
    raise RuntimeError("No published submission to update")
submission = api("/submissions", "POST")
sid = submission["id"]
print("Created submission " + sid, flush=True)
upload_url = submission["fileUploadUrl"]
print("::add-mask::" + upload_url, flush=True)
submission["applicationPackages"] = [
    dict(p, fileStatus="PendingDelete") for p in submission.get("applicationPackages", [])
] + [{"fileName": p.name, "fileStatus": "PendingUpload"} for p in packages]
api("/submissions/" + sid, "PUT", submission)
archive = pathlib.Path(os.environ["RUNNER_TEMP"]) / "store-packages.zip"
with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_STORED) as z:
    for package in packages:
        z.write(package, package.name)
try:
    request(upload_url, "PUT", archive.read_bytes(), {"x-ms-blob-type": "BlockBlob", "Content-Type": "application/zip"})
except Exception:
    raise RuntimeError("Store package upload failed; inspect pending submission in Partner Center") from None
api("/submissions/" + sid + "/commit", "POST")
print("Submitted for certification: " + sid)
