"""Shared inputs for source and resource preparation. No runtime user paths."""
import json
import os
from pathlib import Path

SOURCE = Path(__file__).resolve().parent
ROOT = SOURCE.parent
PINS = json.loads((SOURCE / "pins.json").read_text(encoding="utf-8"))
LOCAL_ARCHIVES = ROOT / ".cache/archives"
CACHE = Path(os.environ.get("INKFLOW_BUILD_CACHE") or
             Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "inkflow-build")
if not CACHE.is_absolute() or CACHE == CACHE.parent:
    raise ValueError("INKFLOW_BUILD_CACHE must be an absolute, non-root directory")
