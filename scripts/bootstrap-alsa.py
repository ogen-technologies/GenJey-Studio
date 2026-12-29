"""Optional local SDK for the audited Ubuntu 26.04 amd64 ABI; no system install.

Run from Studio: python3 scripts/bootstrap-alsa.py ; . scripts/env.sh
On other supported Linux builds, install the distribution's libasound2-dev SDK.
"""
from pathlib import Path
import hashlib
import subprocess

root = Path(__file__).resolve().parents[1]
archive = root / ".tools/downloads/libasound2-dev_1.2.15.3-1ubuntu1.1_amd64.deb"
archive.parent.mkdir(parents=True, exist_ok=True)
url = "https://security.ubuntu.com/ubuntu/pool/main/a/alsa-lib/" + archive.name
if not archive.exists():
    subprocess.run(["curl", "-fsSL", "--max-time", "30", url, "-o", str(archive)], check=True)
if archive.stat().st_size != 120706 or hashlib.sha256(archive.read_bytes()).hexdigest() != \
        "8e4bca41a403957cece9c42c494d3e994fd6a4a72e7eb34481acd08e8eb95c02":
    raise RuntimeError("ALSA SDK checksum/size mismatch; file preserved for inspection")
destination = root / ".tools/alsa"
destination.mkdir(parents=True, exist_ok=True)
subprocess.run(["dpkg-deb", "-x", str(archive), str(destination)], check=True)
print("SDK ALSA local vérifié ; aucun paquet installé ni réglage système modifié.")
