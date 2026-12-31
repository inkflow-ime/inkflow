#!/usr/bin/python3 -I
"""Offline JSON-RPC worker for the MSIME lm_step.ort keystroke format."""
import json
import math
from collections import Counter
from pathlib import Path
import sys

import numpy as np
import onnxruntime as ort


FEATURES = ["position", "lm", "lm_rank", "to_best", "to_leader", "margin",
            "length", "extra", "density", "agreement", "changes", "pool"]


def features(raw, texts, scores):
    """One query per composition. Never include a character ID or the target."""
    scores = list(map(float, scores))
    ordered = sorted(scores, reverse=True)
    counts = Counter((i, ch) for text in texts for i, ch in enumerate(text))
    for j, (text, score) in enumerate(zip(texts, scores)):
        n = len(text)
        consensus = sum(counts[i, ch] for i, ch in enumerate(text)) / (n * len(texts))
        equal = sum(a == b for a, b in zip(text, texts[0]))
        yield [j, score, ordered.index(score), score - ordered[0], score - scores[0],
               ordered[0] - ordered[1], n, n - len(texts[0]), len(raw) / n,
               consensus, max(n, len(texts[0])) - equal, len(texts)]


def load_trees(path):
    # Only numerical splits on finite features. No pickle or executable model.
    def validate(node, depth=0):
        if type(node) in (float, int) and abs(node) <= 1e6:
            return
        if depth >= 12 or not isinstance(node, list) or len(node) != 4:
            raise ValueError("invalid rank tree")
        index, threshold, left, right = node
        if (type(index) != int or not 0 <= index < len(FEATURES)
                or type(threshold) not in (float, int) or not math.isfinite(threshold)):
            raise ValueError("invalid split")
        validate(left, depth + 1)
        validate(right, depth + 1)

    if path.stat().st_size > 2 ** 20:
        raise ValueError("oversize rank model")
    model = json.loads(path.read_bytes())
    trees = model["trees"]
    if model["features"] != FEATURES or not isinstance(trees, list) or not 1 <= len(trees) <= 256:
        raise ValueError("incompatible rank model")
    for tree in trees:
        validate(tree)
    return trees


def predict(trees, row):
    total = 0.
    for node in trees:
        while isinstance(node, list):
            node = node[2 if row[node[0]] <= node[1] else 3]
        total += node
    return total


class Ranker:
    def __init__(self, root, threads):
        path = root / "rank.json"
        self.trees = load_trees(path) if path.is_file() else None
        self.cfg = cfg = json.loads((root / "model.json").read_text(encoding="utf-8"))
        tokens = json.loads((root / "vocab.json").read_text(encoding="utf-8"))["tokens"]
        self.vocab = {s: i for i, s in enumerate(tokens) if len(s) == 1}
        options = ort.SessionOptions()
        options.intra_op_num_threads = threads
        options.add_session_config_entry("session.intra_op.allow_spinning", "0")
        options.inter_op_num_threads = 1
        self.net = ort.InferenceSession(str(root / "lm_step.ort"), options,
                                        providers=["CPUExecutionProvider"])
        shape = (cfg["layers"], cfg["heads"], 0, cfg["head_dim"])
        self.empty = [np.zeros(d, np.float32) for d in (shape, shape, (0, cfg["width"]), (0,))]
        self.raw = ""
        self.context = None

    def encode(self, word):
        return tuple(self.vocab.get(c, self.cfg["unk"]) for c in word)

    def step(self, nodes, positions, visible, candidates, steps, lengths):
        feed = dict(zip(("cache_k", "cache_v", "cache_h", "cache_z"), self.cache))
        feed.update(nodes=np.asarray(nodes, np.int64), positions=np.asarray(positions, np.int64),
                    visible=visible, candidates=candidates, steps=steps,
                    lengths=np.asarray(lengths, np.int64))
        scores, *self.cache = self.net.run(None, feed)
        return scores

    def reset(self, context):
        self.cache = self.empty
        n = len(context)
        self.step(context, range(n), np.tri(n, dtype=bool),
                  np.array([[context[0]]], np.int64), np.zeros((1, 1), np.int64), [1])
        self.context = context
        self.index = {(): n - 1}

    def score(self, context, words):
        # Only prefixes of the same branch are visible. Old siblings in the
        # cache cannot supply evidence for a different sentence.
        bodies = [self.encode(word) for word in words]
        paths = dict.fromkeys(seq[:i] for seq in bodies for i in range(1, len(seq)))
        if self.context != context or len(self.index) + sum(p not in self.index for p in paths) > 512:
            self.reset(context)
        n = len(context)
        first = n - 1 + len(self.index)
        fresh = [p for p in paths if p not in self.index]
        mask = np.zeros((len(fresh), first + len(fresh)), dtype=bool)
        mask[:, :n] = True
        for i, prefix in enumerate(fresh):
            self.index[prefix] = first + i
            for j in range(1, len(prefix) + 1):
                mask[i, self.index[prefix[:j]]] = True
        lengths = list(map(len, bodies))
        batch = np.zeros((len(bodies), max(lengths)), np.int64)
        steps = np.zeros_like(batch)
        for i, seq in enumerate(bodies):
            batch[i, :len(seq)] = seq
            steps[i, :len(seq)] = [self.index[seq[:j]] for j in range(len(seq))]
        return self.step([p[-1] for p in fresh], [n - 1 + len(p) for p in fresh],
                         mask, batch, steps, lengths)

    def rank(self, params):
        raw = params["raw"]
        if not self.raw or not raw.startswith(self.raw) or len(raw) <= len(self.raw):
            self.context = None
        self.raw = raw
        items = params["items"][:32]
        size = len(raw.encode())
        limit = self.cfg["max_positions"]
        slots = [i for i, it in enumerate(items)
                 if it["end"] == size and 0 < len(it["text"]) < limit]
        if len(slots) < 2:
            return []
        leader = items[slots[0]]
        if slots[0] != 0:
            return []
        # A complete dictionary hit is stronger evidence than a sentence
        # assembled from fragments. Keep explicit, non-phonetic choices intact.
        if params["protectWord"] and (leader["match"] == "other" or
                (leader["match"] == "exact" and leader["segments"] == 1)):
            return []
        # The graph charges once per distinct prefix. Long, unrelated
        # alternatives cost far more than several endings of the same phrase.
        # Reserve the first comparison even on very long input.
        selected, prefixes = [], set()
        for i in slots:
            if items[i]["match"] == "other":
                continue
            text = items[i]["text"]
            new = {text[:j] for j in range(1, len(text))} - prefixes
            if len(selected) >= 2 and len(prefixes) + len(new) > params["prefixBudget"]:
                break
            prefixes.update(new)
            selected.append(i)
        if len(selected) < 2:
            return []
        slots = selected
        texts = [items[i]["text"] for i in slots]
        room = min(self.cfg["context_chars"], limit - max(map(len, texts)) - 1)
        before = params.get("context", "")[-room:] if room else ""
        context = (self.cfg["bos"], *self.encode(before))
        scores = self.score(context, texts)
        if not np.isfinite(scores).all():
            return []
        # Compare scores only within this request. The absolute scale of
        # dictionary weights differs by scheme. Bound the influence of outliers.
        base = leader["score"]
        literal = any(items[i]["match"] == "exact" for i in slots)
        if self.trees and params["rankWeight"]:
            weight = params["rankWeight"]
            scores = [float(scores[i]) + weight * predict(self.trees, row)
                      for i, row in enumerate(features(raw, texts, scores))]

        def cost(j):
            item = items[slots[j]]
            value = params["penalty"] * j - float(scores[j])
            if base is not None and item["score"] is not None:
                gap = (base - item["score"]) / len(texts[j])
                value += params["engineWeight"] * min(4., max(-4., gap))
            # A longer reading can win by diluting one improbable character
            # in the mean. Charge only extra splits of a literal leader.
            if leader["match"] == item["match"] == "exact":
                value += params["splitCost"] * max(0, len(texts[j]) - len(texts[0]))
            if literal and item["match"] == "correction":
                value += params["correctionMargin"]
            return value

        order = sorted(range(len(slots)), key=cost)
        result = [it["id"] for it in items]
        for i, j in zip(slots, order):
            result[i] = items[slots[j]]["id"]
        return result


def main():
    ranker = None
    for line in sys.stdin:
        request = json.loads(line)
        if request.get("bytes", 0):
            break
        response = {"jsonrpc": "2.0", "id": request["id"]}
        if request["method"] == "initialize" and request["params"]["protocol"] == 1:
            response["result"] = {"protocol": 1}
        elif request["method"] == "rank":
            if ranker is None:
                ranker = Ranker(Path(__file__).resolve().parent, request["params"]["threads"])
            response["result"] = ranker.rank(request["params"])
        else:
            response["error"] = {"code": -32601, "message": "unsupported method"}
        print(json.dumps(response), flush=True)


if __name__ == "__main__":
    main()
