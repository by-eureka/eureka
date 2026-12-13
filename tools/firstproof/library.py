"""Index Lean source snapshots without loading their (possibly incompatible) oleans."""
import argparse
import re
import sqlite3
import subprocess
from pathlib import Path

EXCLUDE = re.compile(r"(?:first|1st)[ _-]*proof", re.I)
DECL = re.compile(
    r"^(?:@\[[^\n]*?\][ \t]+)?(?:(?:noncomputable|protected|public)[ \t]+)*"
    r"(?:theorem|lemma|def|structure|class|abbrev)\s+([^\s(:{]+)", re.M
)


def words(value):
    return " ".join(re.findall("[A-Za-z]{3,}", re.sub("([a-z])([A-Z])", r"\1 \2", value))).lower()


def statements(root):
    for file in sorted(root.rglob("*.lean")):
        relative = file.relative_to(root.parent)
        if file.is_symlink() or any(p.startswith(".") for p in relative.parts):
            continue
        body = file.read_text(encoding="utf8")
        if EXCLUDE.search(str(relative)) or EXCLUDE.search(body):
            continue
        topic = words(str(relative.with_suffix("")))
        line, pos = 1, 0
        for match in DECL.finditer(body):
            line += body.count("\n", pos, match.start())
            pos = match.start()
            signature = re.split(r":=|\n\n|\n\S(?!(?:\s|:))", body[pos:pos+480])[0]
            yield (topic, words(match[1]), " ".join(signature.split()), f"{relative}:{line}")


def index(database, roots):
    with sqlite3.connect(database) as db:
        db.execute("CREATE TABLE versions (name TEXT PRIMARY KEY, revision TEXT)")
        db.execute("CREATE VIRTUAL TABLE library USING fts5(topic, name, signature, location UNINDEXED, tokenize='porter unicode61')")
        for root in roots:
            revision = subprocess.check_output(
                ["git", "-C", root, "rev-parse", "HEAD"], text=True).strip()
            db.execute("INSERT INTO versions VALUES (?,?)", (root.name, revision))
            db.executemany("INSERT INTO library VALUES (?,?,?,?)", statements(root))
            print(root.name, revision, db.total_changes, flush=True)


def lookup(db, query, limit=5):
    terms = list(dict.fromkeys(words(query).split()))[:12]
    if not terms:
        return []
    expression = " OR ".join(f'"{term}"' for term in terms)
    rows = db.execute(
        """SELECT location,signature FROM library WHERE library MATCH ?
           ORDER BY bm25(library, 1.0, 2.0, 0.5) LIMIT 32""", (expression,))
    hits, seen = [], set()
    for location, declaration in rows:
        path = location.split(":")[0]
        if path not in seen:
            hits.append(f"{location} {declaration}")
            seen.add(path)
        if len(hits) == limit:
            break
    return hits


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("database", type=Path)
    cli.add_argument("roots", type=Path, nargs="+")
    args = cli.parse_args()
    index(args.database, args.roots)
