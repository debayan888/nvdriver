"""Static check for the pinned nvdriver-windows v0.2.0 MSI. Never install or run its payload.

Requires Python olefile and libarchive-c with system libarchive. Supply an
external checkout with both the release tag commit and reviewed update.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
import subprocess

import libarchive
import olefile

RELEASE = "573f9b7178c2337667063d616e8d7f9f80f139de"
UPDATE = "58505a8ac4ff8d53dcb43f02d71f3e196fa8c869"
DIGEST = "84f5c9e2572589c9aa6e1bc00f374aa8d67c9709a225dc9b6c29042c296ef748"
TARGETS = {"28A1", "28E1"}


def inspect(path, repo):
    if path.stat().st_size != 618496 or sha256(path.read_bytes()).hexdigest() != DIGEST:
        raise ValueError("Unknown MSI. Review release provenance before parsing.")
    files = {}
    commands = set()
    with olefile.OleFileIO(str(path)) as db:
        for stream in db.listdir():
            data = db.openstream(stream).read()
            for flag in (b"-SkipTestSigningCheck", b"-Uninstall"):
                if flag in data:
                    commands.add(flag.decode())
            if data.startswith(b"MSCF"):
                with libarchive.memory_reader(data, format_name="cab") as archive:
                    for entry in archive:
                        if entry.pathname in files:
                            raise ValueError("Duplicate cabinet member")
                        files[entry.pathname] = b"".join(entry.get_blocks())

    def source(commit, name):
        return subprocess.check_output(["git", "show", commit + ":" + name], cwd=repo)

    inf = files["FileDriverInf"]
    script = files["FileInstallScript"]
    if inf != source(RELEASE, "packaging/inf/nvdriver_wddm.inf") or script != source(RELEASE, "tools/install_driver.ps1"):
        raise ValueError("Release source mismatch")
    ids = {d.decode() for d in re.findall(rb"PCI\\VEN_10DE&DEV_([A-F0-9]{4})", inf.upper())}
    if len(ids) != 15 or ids & TARGETS:
        raise ValueError("Review target coverage")
    gates = {}
    for commit in (RELEASE, UPDATE):
        code = source(commit, "kernel-wddm/src/gsp_session.rs")
        gates[commit] = b"identity.arch_family != ArchFamily::Blackwell2" in code
    if not all(gates.values()):
        raise ValueError("Recheck live architecture gate")
    return {
        "scope": "Static inspection of pinned installer and upstream source. No signature trust, driver loading, recovery or GPU validation.",
        "msi_sha256": DIGEST, "driver_version": re.search(rb"DriverVer\s*=\s*([^\r\n]+)", inf)[1].decode(),
        "payload_sha256": {k: sha256(v).hexdigest() for k, v in sorted(files.items())},
        "release_inf_and_script_match": True, "installer_strings": sorted(commands),
        "nvidia_device_ids": sorted(ids), "missing_laptop_ids": sorted(TARGETS - ids),
        "blackwell2_check_in_source": gates, "install_candidate": False,
        "audit_sha256": sha256(Path(__file__).read_bytes()).hexdigest()
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("msi", type=Path)
    parser.add_argument("checkout", type=Path)
    args = parser.parse_args()
    print(json.dumps(inspect(args.msi, args.checkout), indent=2))
