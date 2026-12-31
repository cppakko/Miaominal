"""Refresh the bundled models.dev snapshot before release. Not run by Cargo."""
import gzip
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1] / "crates/miaominal-agent/src/catalog"
FIELDS = set("id name canonical_model_id family limit modalities reasoning reasoning_options tool_call interleaved release_date".split())


def compact(models):
    return {key: {k: v for k, v in model.items() if k in FIELDS}
            for key, model in models.items() if isinstance(model, dict) and model.get("id")}


def update(source):
    raw = json.loads(subprocess.check_output([
        "curl", "-fsS", "--retry", "2", "--max-time", "90",
        "https://models.dev/" + source + ".json"]))
    if source == "api":
        data = {key: {"api": provider.get("api"), "models": compact(provider["models"])}
                for key, provider in raw.items() if isinstance(provider.get("models"), dict)}
    else:
        data = compact(raw)
    if not data:
        raise ValueError("Empty catalog")
    encoded = json.dumps(data, separators=(",", ":"), sort_keys=True).encode()
    (ROOT / (source + ".json.gz")).write_bytes(gzip.compress(encoded, mtime=0))
    print(source, len(data), len(encoded))


if __name__ == "__main__":
    for name in ("api", "models"):
        update(name)
