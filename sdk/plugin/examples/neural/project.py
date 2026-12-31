"""Emit an InkFlow plugin manifest without installing or redistributing model files."""
import argparse
import hashlib
import json
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("worker", type=Path)
parser.add_argument("model", type=Path)
parser.add_argument("--target", required=True)
parser.add_argument("--context", type=int, default=0)
parser.add_argument("--pool", type=int, default=20)
parser.add_argument("--penalty", type=float, default=0.0)
parser.add_argument("--debounce", type=int, default=5)
parser.add_argument("--engine-weight", type=float, default=0.06)
parser.add_argument("--split-cost", type=float, default=0.25)
parser.add_argument("--correction-margin", type=float, default=0.8)
parser.add_argument("--protect-word", action=argparse.BooleanOptionalAction, default=True)
parser.add_argument("--threads", type=int, default=4)
parser.add_argument("--prefix-budget", type=int, default=112)
parser.add_argument("--rank-model", type=Path)
parser.add_argument("--rank-weight", type=float, default=0.2)
args = parser.parse_args()
ort_model = args.model.is_dir()
if args.rank_model and (not ort_model or not 0 <= args.rank_weight <= 2):
    parser.error("--rank-model requires an ORT directory and --rank-weight 0..2")
if not 0 <= args.split_cost <= 10:
    parser.error("split-cost 0..10")
if not 1 <= args.prefix_budget <= 512:
    parser.error("prefix-budget 1..512")
if not (0 <= args.debounce <= 100 and 0 <= args.engine_weight <= 1 and
        0 <= args.correction_margin <= 10 and 1 <= args.threads <= 8):
    parser.error("debounce 0..100, engine-weight 0..1, correction-margin 0..10, threads 1..8")
if not (0 <= args.context <= 256 and 2 <= args.pool <= 32 and 0 <= args.penalty <= 10):
    parser.error("context 0..256, pool 2..32, penalty 0..10")


def resource(path, kind, license_id):
    with path.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    return dict(type=kind, version=digest[:16], source=path.name, license=license_id,
                sha256=digest, size=path.stat().st_size, redistribute=False)


entry = "rank.exe" if args.target.startswith("windows-") else "rank"
files = {entry: "worker"}
resources = dict(worker=resource(args.worker, "native", "MIT"))
rule = dict(op="rank", to="sort", pool=args.pool, compact=True, debounceMs=args.debounce)
options = dict(penalty=args.penalty)
if ort_model:
    if not args.target.startswith("linux-"):
        parser.error("the Python lm_step worker requires Linux")
    for name, key in [("model.json", "config"), ("vocab.json", "vocab"), ("lm_step.ort", "weights")]:
        resources[key] = resource(args.model / name, "model", "see model.json attribution")
        files[name] = key
    rule["evidence"] = True
    if args.rank_model:
        resources["ranker"] = resource(args.rank_model, "model", "see rank model attribution")
        files["rank.json"] = "ranker"
        options["rankWeight"] = args.rank_weight
    options.update(engineWeight=args.engine_weight, splitCost=args.split_cost,
                   correctionMargin=args.correction_margin,
                   protectWord=args.protect_word, threads=args.threads, prefixBudget=args.prefix_budget)
else:
    resources["weights"] = resource(args.model, "model", "see model attribution")
    files["model.safetensors"] = "weights"
if args.context:
    rule["beforeCursor"] = args.context
script = """const page = JSON.parse(input);
if (page.items.length < 2 || !page.raw) return {order:[]};
const worker = await job.native.open("neural");
const order = await worker.call("rank", {
    raw:page.raw, items:page.items, context:page.beforeCursor || "", OPTIONS
});
return {order}
"""
project = dict(
    id="neural_rank", name="本地整句重排", entry="main.js",
    files={"main.js": "export default () => ({})",
           "sort.ts": script.replace("OPTIONS", json.dumps(options)[1:-1])},
    jobs={"sort": "sort.ts"}, input=[rule],
    resources=resources,
    workers={"neural": dict(mode="session", targets={
        args.target: dict(entry=entry, files=files)
    })},
)
print(json.dumps(project, ensure_ascii=False, indent=2))
