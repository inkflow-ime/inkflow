"""Read-only Linux replay through the public InkFlow C ABI, on one thread."""
import ctypes as c
import json
import hashlib
import shutil
import os
from contextlib import contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory
from time import perf_counter_ns

ROOT = Path(__file__).resolve().parents[1]
SPEC = json.loads((ROOT / "source/bindings/spec/protocol.json").read_text())
KEY = SPEC["actions"]
LIMIT = SPEC["panel"]["MAX_CANDIDATES"]
CORE = ROOT / "build/linux/lib/libinkflow_core.so"
RESOURCES = ROOT / "build/linux/resources"


def compact(data):
    return json.dumps(data, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def replay_config(profile=None, count=5):
    scheme = profile["id"] if profile else "quanpin"
    config = f"scheme={scheme}\ncount={count}\n" + """output_script=simplified
chinese=1
inline=1
split=1
mixed=1
learning=0
vocabulary={}
pack_scopes={}
packs={}
"""
    if profile:
        config += "profiles=" + compact({"items": {scheme: profile}}) + "\n"
    return config


CONFIG = replay_config()

# Optional frozen C arm. Never read the user's installed configuration.
BIGRAM = os.getenv("INKFLOW_EVAL_BIGRAM")
MODEL_SHA = "53c1561cead0314a12c37e5ad2656b064b6e87891ce5e180b602b68b5a57f0d5"
if BIGRAM:
    with open(BIGRAM, "rb") as data:
        if hashlib.file_digest(data, "sha256").hexdigest() != MODEL_SHA:
            raise ValueError("Expected msime-dictionary dict-v2.1.2 bigram")

    catalog = json.loads((ROOT / "source/engine/schemes.json").read_text())
    profile = next(s for s in catalog["schemes"] if s["id"] == "quanpin")
    profile["sentence"].update(gain="pairs", scale=2)
    profile.update(id="eval_bi", bigram=dict(
        kind="bigram", format=1, entries=1_000_000, source="msime-dictionary dict-v2.1.2",
        size=12_000_016, sha256=MODEL_SHA, license="external-evaluation-only", redistribute=False))
    profile["version"] = hashlib.sha256(compact(profile).encode()).hexdigest()
    CONFIG = replay_config(profile)


# Same field order and alignment as source/core/input.h. No byte offsets.
U, S, P = c.c_uint32, c.c_char_p, c.c_void_p


class Frame(c.Structure):
    _fields_ = [
        ("token", c.c_uint64),
        *((name, U) for name in "handled composing caret focus_end offset selected page_size count".split()),
        ("commit", S), ("raw", S), ("display", S), ("words", S * LIMIT),
        ("actions", U * LIMIT),
        *((name, U) for name in "chinese url tool has_next pending button_count transient trailing resuming".split()),
        ("closing", S), ("panel", S), ("status", S), ("annotations", S * LIMIT), ("continuation", c.c_uint64 * 2),
    ]

    def candidates(self):
        if self.count > LIMIT:
            raise RuntimeError("InkFrame ABI mismatch")
        return [word.decode() for word in self.words[:self.count]]


class InputError(Exception):
    pass


class Session:
    def __init__(self, lib, handle):
        self.lib = lib
        self.handle = handle
        self.frame = Frame()

    def clear(self):
        self.lib.ink_clear(self.handle)

    def idle(self):
        self.lib.ink_idle(self.handle)

    def key(self, key, token=0, row=0):
        # Strings in frame are borrowed only until the next operation.
        start = perf_counter_ns()
        rc = self.lib.ink_key(self.handle, key, 0, token, row, c.byref(self.frame))
        elapsed = perf_counter_ns() - start
        if rc:
            raise InputError(f"rc_{rc}")
        if self.frame.pending:
            raise RuntimeError("Unexpected asynchronous page in isolated replay")
        return elapsed


@contextmanager
def isolated(*, config=None, resources=()):
    lib = c.CDLL(str(CORE))
    for name, result, args in [
        ("ink_runtime_new", P, [S, S, S]),
        ("ink_runtime_free", None, [P]),
        ("ink_session_new", P, [P, U]),
        ("ink_session_free", None, [P]),
        ("ink_clear", None, [P]),
        ("ink_idle", None, [P]),
        ("ink_key", c.c_int32, [P, U, U, c.c_uint64, U, c.POINTER(Frame)]),
    ]:
        fn = getattr(lib, name)
        fn.restype, fn.argtypes = result, args

    with TemporaryDirectory(prefix="inkflow-eval-") as directory:
        work = Path(directory) / "inkflow"
        work.mkdir()
        if resources or BIGRAM:
            objects = work.with_name("inkflow-studio") / "objects"
            objects.mkdir(parents=True)
            for path in resources:
                with path.open("rb") as stream:
                    if hashlib.file_digest(stream, "sha256").hexdigest() != path.name:
                        raise ValueError("Resource digest mismatch")
                shutil.copyfile(path, objects / path.name)
            if not resources:
                shutil.copyfile(BIGRAM, objects / MODEL_SHA)
        (work / "input.conf").write_text(CONFIG if config is None else config)
        # NULL profile prevents live plugins, personal programs and learning.
        runtime = lib.ink_runtime_new(os.fsencode(RESOURCES), os.fsencode(work), None)
        if not runtime:
            raise RuntimeError("Cannot create InkRuntime")
        try:
            handle = lib.ink_session_new(runtime, LIMIT)
            if not handle:
                raise RuntimeError("Cannot create InkSession")
            try:
                yield Session(lib, handle)
            finally:
                lib.ink_session_free(handle)
        finally:
            lib.ink_runtime_free(runtime)
