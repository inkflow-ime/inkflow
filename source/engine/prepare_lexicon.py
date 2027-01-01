"""Adapt pinned Ice and OpenCC archives to the public Rust compiler."""
import subprocess
from collections import defaultdict
import hashlib
import json
from pathlib import Path
import re
import shutil
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
CATALOG = json.loads((HERE / "schemes.json").read_text("utf8"))


def rows(file):
    # The upstream uses both text/code/weight and text/weight tables.
    with file.open(encoding="utf-8-sig") as stream:
        columns = []
        header = False
        for line in stream:
            if line.startswith("..."):
                break
            if line.startswith("columns:"):
                header = True
            elif header and line.startswith("  - "):
                columns.append(line.split()[1])
            elif not line.startswith(" "):
                header = False
        else:
            raise ValueError(file)
        columns = columns or ["text", "code", "weight"]
        for line in stream:
            if line.startswith("#") or not line.strip():
                continue
            row = dict(zip(columns, line.rstrip("\r\n").split("\t")))
            word = row["text"].strip()
            code = " ".join(row.get("code", "").split())
            weight = row.get("weight", "").strip()
            if weight.endswith("%"):
                raise ValueError(f"{file}: percentage weight requires a preset vocabulary")
            if word and not any(ord(c) < 32 for c in word):
                yield word, code, float(weight or 0)


def terms(src):
    result = {}
    for word, code, _ in rows(src / "en_dicts/en_ext.dict.yaml"):
        if (re.fullmatch("[A-Za-z]{5,24}", code)
                and re.search("[a-z][A-Z]|[A-Z]{2}| ", word)
                and re.sub("[ .]", "", word).lower() == code.lower()):
            result.setdefault(code.lower(), word)
    for word in (HERE / "terms.txt").read_text("utf8").splitlines():
        result[re.sub("[ .]", "", word).lower()] = word
    return result


def shoudao():
    zero = dict(a="aa", ai="ai", an="an", ao="ao", ang="ay", e="ue", ei="ui",
                en="en", eng="uf", er="er", o="oo", ou="ou")
    initials = dict(sh="e", ch="i", zh="v")
    finals = dict(iu="q", ua="w", ia="w", e="e", ie="r", uan="t", ang="y", u="u",
                  i="i", o="o", uo="o", iao="p", a="a", ou="s", ao="d", eng="f",
                  uai="g", ing="g", ong="h", iong="h", an="j", en="k", ai="l",
                  ue="l", un="z", iang="x", uang="x", in_="c", v="v", ui="v",
                  ve="b", ian="n", ei="m")
    finals["in"] = finals.pop("in_")
    def encode(s):
        m = re.fullmatch("(sh|ch|zh|[bpmfdtnlgkhjqxrzcsyw])([a-z]+)", s)
        if m and m[2] in finals:
            return initials.get(m[1], m[1]) + finals[m[2]]
        return zero.get(s)
    return encode


def algebra(path):
    section = path.read_text("utf8").split("\n  algebra:", 1)[1]
    for line in section.splitlines():
        if not line.startswith("    - "):
            if line and not line.startswith((" ", "#")):
                break
            continue
        rule = line[6:].split("#", 1)[0].strip().strip('"')
        op, pattern, *args = rule.split("/")
        if op == "xlit":
            yield op, str.maketrans(pattern, args[0]), ""
        elif op in ("derive", "xform", "erase", "abbrev"):
            yield op, re.compile(pattern), re.sub(r"\$(\d)", r"\\g<\1>", args[0])
        else:
            raise ValueError(rule)


def layouts(src, inventory):
    result = {}
    spelling = {}
    for sid, scheme in CATALOG["layouts"].items():
        table = defaultdict(list)
        abbreviated = defaultdict(set)
        if scheme["encoder"] == "shoudao":
            encode = shoudao()
            for s in sorted(inventory):
                if (code := encode(s)):
                    table[code].append([s, 0])
        else:
            rules = list(algebra(src / (scheme["schema"] + ".schema.yaml")))
            if scheme["initials"]:
                for pattern, value in [(r"^([jqxnlbpmtd])ian$", r"\1ain"),
                                       (r"^([bpmfdtnljqxyz])in$", r"\1ni"),
                                       (r"^([gkhzcldtsnr])uo$", r"u\1o")]:
                    rules.append(("derive", re.compile(pattern), value))
            for s in sorted(inventory):
                forms = {s: 0}
                for op, pattern, value in rules:
                    if op == "abbrev":
                        # Keep alternatives as a single constrained edge, never expand words.
                        if scheme["initials"] and s in forms and pattern.search(s):
                            abbreviated[pattern.sub(value, s)].add(s)
                        continue
                    for old, cost in list(forms.items()):
                        if op == "xlit":
                            new = old.translate(pattern)
                        elif not pattern.search(old):
                            continue
                        else:
                            new = pattern.sub(value, old)
                        if op != "derive":
                            del forms[old]
                        if op == "derive" and scheme["initials"]:
                            # Accepted keyboard spellings of ü are aliases, not typing errors.
                            alias = pattern.pattern in {r"^([nl])ve$", r"^([jqxy])u",
                                                        r"^([nl])ue$", r"^([jqxy])v"}
                            cost = -1 if alias and cost <= 0 else max(0, cost) + 1
                        if op != "erase" and new:
                            if forms.get(new) != 0:
                                forms[new] = min(cost, forms.get(new, cost))
                for code, cost in forms.items():
                    table[code].append([s, 255 if cost == -1 else cost])
        result[sid] = table
        if abbreviated:
            spelling[sid] = [
                dict(code=code, kind="abbreviation", readings=sorted(values),
                     cost=6 if code in table else 4)
                for code, values in sorted(abbreviated.items())
            ]
    return dict(version=1, layouts=result, abbreviations=spelling)


def prepare(src, tmp, out, traditional):
    inventory = set()
    sources = []
    root = src / "rime_ice.dict.yaml"
    names = re.findall(r"^  - (cn_dicts/[a-z0-9_]+)\s", root.read_text("utf8"), re.M)
    if not names:
        raise ValueError("missing Ice dictionaries")
    for path in [*(src / (name + ".dict.yaml") for name in names), root]:
        target = tmp / (path.name + ".tsv")
        with target.open("w", encoding="utf8", newline="\n") as f:
            for word, code, weight in rows(path):
                if code and not re.fullmatch(r"[a-zA-Z]+( [a-zA-Z]+)*", code):
                    raise ValueError("unsupported Ice code in " + path.name)
                inventory.update(s for s in code.split() if s.islower())
                print(code, word, weight, sep="\t", file=f)
        sources.append(dict(path=str(target), format="tsv", weight="frequency",
                            license="GPL-3.0-only", redistribute=True, derive=True))
    requests = {"phonetic": dict(kind="phonetic", sources=sources, output=str(out / "phonetic.lex"))}
    auxiliary = {name: defaultdict(list) for name in ("radical", "english", "emoji")}
    for word, code, _ in rows(src / "radical_pinyin.dict.yaml"):
        key = code.replace("'", "")
        if code and len(auxiliary["radical"][key]) < 32 and word not in auxiliary["radical"][key]:
            auxiliary["radical"][key].append(word)
    for word, code, _ in rows(src / "en_dicts/en.dict.yaml"):
        if word.isascii() and word.isalpha():
            auxiliary["english"][word.lower()] = [word]
    for row in (src / "opencc/emoji.txt").read_text("utf8").splitlines():
        if "\t" in row:
            word, symbols = row.split("\t", 1)
            auxiliary["emoji"][word] = [s for s in symbols.split() if s != word][:8]
    auxiliary["traditional"] = {k: [v] for k, v in traditional.items()}
    auxiliary["terms"] = {k: [v] for k, v in terms(src).items()}
    for name, table in sorted(auxiliary.items()):
        target = tmp / (name + ".tsv")
        with target.open("w", encoding="utf8", newline="\n") as f:
            for key, values in table.items():
                for value in values:
                    print(key, value, sep="\t", file=f)
        license_id = "Apache-2.0" if name == "traditional" else "GPL-3.0-only"
        requests[name] = dict(kind="mapping", sources=[dict(path=str(target), format="tsv",
                               license=license_id, redistribute=True)], output=str(out / (name + ".lex")))
    command = ["cargo", "+" + BUILD["rust"], "run", "--quiet", "--locked", "--release",
               "--manifest-path", str(HERE.parent / "Cargo.toml"), "-p", "inkflow-lexicon", "--features", "compiler"]
    reports = json.loads(subprocess.check_output(command, input=json.dumps(list(requests.values())).encode()))
    for entry, name in zip(reports[0]["sources"], [*names, "rime_ice"], strict=True):
        entry["file"] = name + ".dict.yaml"
    metadata = {name: report["resource"] for name, report in zip(requests, reports, strict=True)}
    layout = json.dumps(layouts(src, inventory), ensure_ascii=False, sort_keys=True).encode()
    (out / "layouts.json").write_bytes(layout)
    pairs = (HERE / "context.bin").read_bytes()
    if hashlib.sha256(pairs).hexdigest() != BUILD["lexicon"]["context"]:
        raise ValueError("context integrity")
    (out / "context.bin").write_bytes(pairs)
    manifest = dict(resources=metadata, layouts=hashlib.sha256(layout).hexdigest(),
                    context=BUILD["lexicon"]["context"])
    (out / "manifest.json").write_bytes(json.dumps(manifest, sort_keys=True, indent=2).encode())
    (out / "sources.json").write_bytes(json.dumps(dict(zip(requests, reports)), indent=2).encode())
    for file in out.iterdir():
        file.chmod(0o644)


def build(archive, opencc, dest):
    dest.parent.mkdir(parents=True,exist_ok=True)
    traditional = {}
    with tarfile.open(opencc) as data:
        for part in ("STCharacters", "STPhrases"):
            path=f"OpenCC-ver.1.1.9/data/dictionary/{part}.txt"
            for line in data.extractfile(path).read().decode("utf8").splitlines():
                if not line or line.startswith("#"):
                    continue
                key, values = line.split("\t")
                traditional[key] = values.split(" ")[0]
    with tempfile.TemporaryDirectory(dir=dest.parent) as folder:
        tmp = Path(folder)
        with tarfile.open(archive) as tar:
            tar.extractall(tmp, filter="data")
        src = next(tmp.glob("rime-ice-*"))
        prepare(src, tmp, dest, traditional)


def stage(dest, ice, cc):
    build(ice,cc,dest)
    licenses=dest / "licenses"
    licenses.mkdir(exist_ok=True)
    for name,file in (("rime-ice",ice),("OpenCC",cc)):
        with tarfile.open(file) as tar:
            item=next(i for i in tar if i.name.count("/")==1 and i.name.split("/")[-1].lower().startswith("license"))
            (licenses/(name+".LICENSE")).write_bytes(tar.extractfile(item).read())
        shutil.copyfile(file,licenses/file.name)
    (licenses/"CHANGES.txt").write_text("InkFlow builds its own phonetic index, initial keys and layouts from rime-ice. Simplified to traditional conversion uses the first OpenCC ST mapping. See source/engine/prepare_lexicon.py and source/pins.json.\n")


if __name__ == "__main__":
    sys.path.insert(0, str(HERE.parent))
    from engine import archive, BUILD
    if sys.argv[1] == "--verify":
        folder = Path(sys.argv[2])
        manifest = json.loads((folder / "manifest.json").read_bytes())
        data = (folder / "layouts.json").read_bytes()
        if json.loads(data)["version"] != 1 or hashlib.sha256(data).hexdigest() != manifest["layouts"]:
            raise ValueError("layout integrity")
        if (manifest["context"] != BUILD["lexicon"]["context"]
                or hashlib.sha256((folder / "context.bin").read_bytes()).hexdigest() != manifest["context"]):
            raise ValueError("context integrity")
        for key in ("phonetic", "radical", "terms", "traditional", "english", "emoji"):
            entry = manifest["resources"][key]
            with (folder / (key + ".lex")).open("rb") as f:
                if (entry["format"] != 3 or entry["kind"] != ("phonetic" if key == "phonetic" else "mapping")
                        or f.read(8) != b"INKLEX03" or f.seek(0, 2) != entry["size"]):
                    raise ValueError("lexicon metadata")
                f.seek(0)
                if hashlib.file_digest(f, "sha256").hexdigest() != entry["sha256"]:
                    raise ValueError("lexicon integrity")
        sys.exit(0)
    dest = Path(sys.argv[1]).resolve()
    dest.parent.mkdir(parents=True, exist_ok=True)
    url, sha = BUILD["lexicon"]["ice"]
    other, digest = BUILD["lexicon"]["opencc"]
    ice = archive("rime-ice.tar.gz", sha, url)
    cc = archive("opencc-1.1.9.tar.gz", digest, other)
    with tempfile.TemporaryDirectory(dir=dest.parent) as temp:
        fresh = Path(temp) / "new"
        fresh.mkdir()
        stage(fresh, ice, cc)
        old = dest.with_name(dest.name + ".previous")
        if old.exists():
            raise RuntimeError("resolve interrupted lexicon build before replacing " + str(old))
        if dest.exists():
            dest.rename(old)
        try:
            fresh.rename(dest)
        except OSError:
            if old.exists():
                old.rename(dest)
            raise
        if old.exists():
            shutil.rmtree(old)
