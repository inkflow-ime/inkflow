"""Offline full-pinyin LambdaRank training. Use only public or licensed text."""
import argparse
import bz2
import hashlib
import json
import os
from pathlib import Path
import random
import re
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "sdk/plugin/examples/neural"))


def prepare(args):
    from opencc import OpenCC
    from pypinyin import lazy_pinyin

    if args.limit < 1:
        raise ValueError("Expected a positive sample limit")
    converter = OpenCC("t2s")
    texts = set()
    with bz2.open(args.dump, "rt", encoding="utf-8") as stream:
        for line in stream:
            for phrase in re.split('[，。！？；、：…“”「」,!?]', line.rstrip().split('\t')[2]):
                if re.fullmatch('[一-鿿]{4,17}', phrase):
                    texts.add(converter.convert(phrase))
    texts = sorted(texts)
    random.Random(813).shuffle(texts)
    seen = set()
    for text in texts:
        raw = "".join(lazy_pinyin(text))
        if raw.isascii() and raw.isalpha() and raw not in seen:
            seen.add(raw)
            print(raw, text, sep='\t')
            if len(seen) == args.limit:
                break


def collect(args):
    if os.getenv("INKFLOW_EVAL_BIGRAM"):
        raise ValueError("Unset INKFLOW_EVAL_BIGRAM before training")
    import core
    from ort_rank import Ranker

    if not 0 <= args.part < args.parts:
        raise ValueError("Invalid shard")
    scheme = json.loads(args.profile.read_bytes())
    objects = []
    for key in ("bigram", "trigram"):
        if key in scheme:
            digest = scheme[key]["sha256"]
            if not re.fullmatch("[0-9a-f]{64}", digest):
                raise ValueError("Invalid resource digest")
            objects.append(args.objects / digest)
    config = core.replay_config(scheme, count=core.LIMIT)
    ranker = Ranker(args.model, 1)
    with core.isolated(config=config, resources=objects) as session, args.tsv.open() as stream:
        session.key(ord("a"))  # Start dictionary loading before the first query.
        time.sleep(.4)
        for i, line in enumerate(stream):
            if i % args.parts != args.part:
                continue
            raw, gold = line.strip().split("\t")
            if not re.fullmatch("[a-z]+", raw):
                raise ValueError("Expected lowercase pinyin")
            session.clear()
            for key in raw.encode():
                session.key(key)
            words = session.frame.candidates()[:args.pool]
            if len(words) < 2 or gold not in words:
                continue
            ranker.context = None
            scores = ranker.score((ranker.cfg["bos"],), words)
            print(json.dumps([raw, gold, words, list(map(float, scores))],
                             ensure_ascii=False, allow_nan=False))


def export(node):
    if "leaf_value" in node:
        return node["leaf_value"]
    if node["decision_type"] != "<=":
        raise ValueError("Expected numerical features")
    return [node["split_feature"], node["threshold"],
            export(node["left_child"]), export(node["right_child"])]


def fit(args):
    import lightgbm as lgb
    import numpy as np
    from ort_rank import FEATURES, features, load_trees, predict

    # Split on the input, never individual candidates. Keep a separate test fold.
    splits = ("test", "validation", "train")
    groups = {name: [] for name in splits}
    seen = set()
    for path in args.data:
        with path.open() as stream:
            for line in stream:
                raw, gold, words, scores = json.loads(line)
                if raw in seen:
                    raise ValueError("Repeated query")
                seen.add(raw)
                fold = int(hashlib.sha256(raw.encode()).hexdigest(), 16) % 10
                groups[splits[min(fold, 2)]].append((raw, gold, words, scores))

    if not all(groups.values()):
        raise ValueError("Need queries in all three splits. Use a larger corpus.")

    def matrix(group):
        rows, labels, sizes = [], [], []
        for raw, gold, words, scores in sorted(group):
            rows.extend(features(raw, words, scores))
            labels.extend(int(word == gold) for word in words)
            sizes.append(len(words))
        return np.asarray(rows), np.asarray(labels), np.asarray(sizes)

    def dataset(group):
        x, y, sizes = matrix(group)
        return lgb.Dataset(x, label=y, group=sizes, feature_name=FEATURES)

    booster = lgb.train(dict(objective="lambdarank", metric="ndcg", ndcg_eval_at=[1, 5],
                             learning_rate=.07, num_leaves=15, max_depth=6,
                             min_data_in_leaf=80, num_threads=4, verbosity=-1,
                             deterministic=True, force_col_wise=True, seed=813),
                        dataset(groups["train"]), num_boost_round=150,
                        valid_sets=[dataset(groups["validation"])],
                        callbacks=[lgb.early_stopping(15, first_metric_only=True, verbose=False)])
    model = dict(features=FEATURES, source=args.source,
                 trees=[export(tree["tree_structure"]) for tree in booster.dump_model()["tree_info"]])
    args.output.write_text(json.dumps(model, separators=(",", ":"), allow_nan=False))
    trees = load_trees(args.output)
    print("trees", len(trees), "queries/candidates by train, validation, test",
          [(len(groups[k]), sum(len(q[2]) for q in groups[k])) for k in reversed(splits)])

    def hits(group, weights):
        x, y, sizes = matrix(group)
        learned = np.array([predict(trees, row) for row in x])
        np.testing.assert_allclose(learned, booster.predict(x), rtol=1e-10, atol=1e-10)
        starts = np.cumsum(sizes) - sizes
        results = {}
        for w in weights:
            values = x[:, FEATURES.index("lm")] + w * learned
            good = sum(y[i + values[i:i+n].argmax()] for i, n in zip(starts, sizes))
            print("weight", w, "hits", int(good), "/", len(group))
            results[w] = int(good)
        return results

    print("validation")
    scores = hits(groups["validation"], [.05, .1, .2, .4, .8, 1., 2.])
    weight = max(scores, key=scores.get)  # Prefer the smallest weight on ties.
    print("selected --rank-weight", weight)
    print("test (LM only, LM + learned)")
    hits(groups["test"], [0., weight])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(required=True)
    p = commands.add_parser("prepare")
    p.add_argument("dump", type=Path)
    p.add_argument("--limit", type=int, default=30000)
    p.set_defaults(run=prepare)
    p = commands.add_parser("collect")
    for name in ("tsv", "profile", "objects", "model"):
        p.add_argument(name, type=Path)
    p.add_argument("--pool", type=int, choices=range(2, 33), default=20)
    p.add_argument("--part", type=int, default=0)
    p.add_argument("--parts", type=int, default=1)
    p.set_defaults(run=collect)
    p = commands.add_parser("fit")
    p.add_argument("data", type=Path, nargs="+")
    p.add_argument("--output", required=True, type=Path)
    p.add_argument("--source", required=True)
    p.set_defaults(run=fit)
    args = parser.parse_args()
    args.run(args)
