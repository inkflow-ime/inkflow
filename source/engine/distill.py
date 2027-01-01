"""Rebuild context.bin offline with NumPy and onnxruntime 1.32.0 on CPU.

Run python3 distill.py MODEL_DIR context.bin. The directory holds the three
rerank-v2 artifacts renamed as below. Ordinary builds copy the checked-in table.
"""
import hashlib
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "sdk/plugin/examples/neural"))
from ort_rank import Ranker

# chinese-ime-lm rerank-v2 8x448, Apache-2.0. See NOTICE.md.
FILES = {
    "lm_step.ort": "827d9ecae4fdfb8ac06d15fbcef827705a55f72ea5e39c96f805f2f1350ee58f",
    "model.json": "fdeb4f150fd6a9f937b130ccef4f3248436a9b783202e125fd0a2d1fe3661283",
    "vocab.json": "d7fb2e70de9f0c2c65b822a8fbf604655bfef6d0dcd8f1975d73f1cd5ea7f038",
}
SIZE = 2048


def distill(root):
    for name, sha in FILES.items():
        if hashlib.sha256((root / name).read_bytes()).hexdigest() != sha:
            raise ValueError(name)
    net = Ranker(root, 1)
    vocab = [(ord(c), token) for c, token in net.vocab.items() if "一" <= c <= "鿿"][:SIZE]
    index = np.zeros(0x5200, "<u2")
    for i, (code, _) in enumerate(vocab, 1):
        index[code - 0x4e00] = i
    assert len(vocab) == SIZE
    targets = np.array([t for _, t in vocab], np.int64)[:, None]
    out = bytearray(index.tobytes())
    for start in range(0, SIZE, 96):
        # Independent single-character prompts. Every node sees BOS and itself only.
        net.reset((net.cfg["bos"],))
        nodes = targets[start:start + 96, 0]
        visible = np.eye(len(nodes), len(nodes) + 1, k=1, dtype=bool)
        visible[:, 0] = True
        base = net.step(nodes, [1] * len(nodes), visible, targets,
                        np.zeros_like(targets), np.ones(SIZE, np.int64))
        for i in range(len(nodes)):
            scores = net.step([], [], visible[:0], targets,
                              np.full_like(targets, i + 1), np.ones(SIZE, np.int64))
            # Discount the unconditional prior already represented by word frequency.
            gain = scores - 0.2 * base + 5
            bins = np.clip(np.rint((gain + 2) * 2.5), 0, 15).astype(np.uint8)
            out.extend((bins[::2] | (bins[1::2] << 4)).tobytes())
    return out


if __name__ == "__main__":
    model, output = map(Path, sys.argv[1:])
    data = distill(model)
    output.write_bytes(data)
    print(hashlib.sha256(data).hexdigest(), output)
