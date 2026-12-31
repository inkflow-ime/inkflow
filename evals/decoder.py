"""Replay the pinned public sentences-ctx-v1 inputs without live context."""
import argparse
import gzip
import json
import math
from collections import defaultdict
from pathlib import Path

from run import digest, metadata, score, summary

SAMPLED_SHA = "00687bff34192338ea27a9fadb4f621ddab17ab1665b50da56bcaf0e68eeadda"


def paired(rows, previous):
    if rows.keys() != previous.keys():
        raise ValueError("Different samples")
    diff = {}
    for key, before in previous.items():
        after = rows[key]
        if after[0] != before[0]:
            raise ValueError("Different input groups")
        for metric, i in (("space", 1), ("page", 2)):
            counts = diff.setdefault(after[0] + "/" + metric, dict(gain=0, loss=0, n=0))
            counts["n"] += 1
            counts["gain"] += after[i] and not before[i]
            counts["loss"] += before[i] and not after[i]
    for counts in diff.values():
        n = counts["n"]
        changed = counts["gain"] + counts["loss"]
        delta = (counts["gain"] - counts["loss"]) / n
        # Paired differences are -1, 0, 1. Normal approximation on independent items.
        se = math.sqrt(max(0, changed/n - delta**2) / (n-1))
        counts.update(delta=delta, lower95=delta-1.96*se, upper95=delta+1.96*se)
    full = [k[:-3] + ".wm" for k, r in previous.items() if k.endswith(".wf") and r[1]]
    if not full:
        raise ValueError("Missing word pairs")
    diff["fixed_full"] = dict(n=len(full), before=sum(not previous[k][2] for k in full),
                              after=sum(not rows[k][2] for k in full))
    return diff


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sampled", type=Path)
    parser.add_argument("--jobs", type=int, default=1, choices=range(1, 9))
    parser.add_argument("--baseline", type=Path)
    args = parser.parse_args()
    if digest(args.sampled) != SAMPLED_SHA:
        raise ValueError("Expected pinned sampled.jsonl.gz")
    cases = []
    with gzip.open(args.sampled, "rt", encoding="utf8") as src:
        for item in map(json.loads, src):
            group = item["level"] + "/" + item["style"]
            cases.append((item["id"], group, item["input"].encode("ascii"), [item["gold"]]))
    env = metadata(args.jobs)
    env.pop("cases")
    env["sampled"] = SAMPLED_SHA
    groups = defaultdict(list)
    rows = {}
    for r in score(cases, args.jobs):
        groups[r["domain"]].append(r)
        rows[r["id"]] = [r["domain"], r["space"], 0 < r["rank"] <= 5]
    if len(rows) != len(cases):
        raise ValueError("Repeated sample IDs")
    report = dict(environment=env, groups={k: summary(v) for k, v in groups.items()}, rows=rows)
    if args.baseline:
        baseline = json.loads(args.baseline.read_text())
        for field in ("sampled", "engine", "jobs", "config"):
            if baseline["environment"][field] != env[field]:
                raise ValueError("Baseline differs in " + field)
        report["paired"] = paired(rows, baseline["rows"])
    print(json.dumps(report))


if __name__ == "__main__":
    main()
