#!/usr/bin/env python3
"""Build a self-contained Alexa helper, outside the checkout. No account data.

Use a virtualenv with lights-alexa-requirements.txt and PyInstaller installed.
Pass the resulting executable to Cargo through KAGAZ_ALEXA_HELPER.
"""
import argparse
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    output = args.output.resolve()
    source = Path(__file__).resolve().parent
    repo = source.parent
    if output == repo or repo in output.parents:
        parser.error("Put helper build output outside the checkout on a Linux filesystem.")
    output.mkdir(parents=True, exist_ok=True)
    # Copy only public source. Python code-object filenames must not contain
    # the checkout's machine-specific path or any private runtime profile.
    with tempfile.TemporaryDirectory(prefix="kagaz-alexa-build-") as work:
        work = Path(work)
        for name in ("lights-alexa-helper.py", "lights_alexa.py"):
            shutil.copyfile(source / name, work / name)
        subprocess.run([sys.executable, "-m", "PyInstaller", "--noconfirm", "--clean", "--onefile", "--noupx",
                        "--name", "kagaz-alexa-helper", "--distpath", str(output),
                        "--workpath", str(work / "build"), "--specpath", str(work),
                        "--collect-all", "alexapy", "--collect-all", "authcaptureproxy", "--collect-data", "certifi",
                        str(work / "lights-alexa-helper.py")], cwd=work, check=True)


if __name__ == "__main__":
    main()
