"""Render native agent scenes with isolated shell_preview settings."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import argparse
import os
import struct
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
SCENES = ("chat", "edit", "flow", "approval", "diff", "recovery", "history", "references", "provider", "terminal")
WIDTHS = (300, 356, 400, 480, 720)
OUTPUT = ROOT / "target/agent-preview"


def render(job):
    theme, width, scene = job
    binary = ROOT / 'target/debug/examples' / ('shell_preview.exe' if os.name == 'nt' else 'shell_preview')
    path = OUTPUT / f"{scene}-{theme}-{width}.png"
    path.parent.mkdir(parents=True, exist_ok=True)
    height = 740
    # shell_preview creates a private database and mock profile beside its PNG.
    # Keep only the verified screenshot, even if a renderer times out.
    with tempfile.TemporaryDirectory(dir=OUTPUT) as folder:
        temporary = Path(folder) / path.name
        subprocess.run(
            [binary, temporary, str(width), str(height), theme, "14", "#749FFF", f"agent-{scene}"],
            check=True, cwd=ROOT, timeout=90, stdout=subprocess.DEVNULL,
        )
        with temporary.open("rb") as f:
            header = f.read(24)
        w, h = struct.unpack(">II", header[16:24])
        if header[:8] != b"\x89PNG\r\n\x1a\n" or w * height != h * width:
            raise ValueError(f"Unexpected render dimensions {w} x {h} for {path}")
        temporary.replace(path)
    print(path.name, flush=True)


def package_matrix():
    """Bundle only rendered panels. Never include temporary profile directories."""
    template = Path(__file__).with_name("agent_preview.html")
    index = OUTPUT / "index.html"
    index.write_bytes(template.read_bytes())
    with zipfile.ZipFile(OUTPUT / "agent-preview.zip", "w", zipfile.ZIP_DEFLATED) as archive:
        archive.write(index, index.name)
        for scene in SCENES:
            for theme in ("dark", "light"):
                for width in WIDTHS:
                    name = f"{scene}-{theme}-{width}.png"
                    archive.write(OUTPUT / name, name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--matrix", action="store_true")
    parser.add_argument("--skip-build", action="store_true")
    parser.add_argument("--jobs", type=int, default=2)
    options = parser.parse_args()
    if not options.skip_build:
        subprocess.run(["cargo", "build", "-p", "miaominal-ui", "--example", "shell_preview"],
                       check=True, cwd=ROOT)
    jobs = [(theme, w, s) for theme in ("dark", "light")
            for w in ((400, 300, 356, 480, 720) if options.matrix else (400,)) for s in SCENES]
    with ThreadPoolExecutor(max_workers=options.jobs) as pool:
        list(pool.map(render, jobs))
    if options.matrix:
        package_matrix()
