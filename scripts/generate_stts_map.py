#!/usr/bin/env python3
"""Generate LiuFlow's static character map from UCL_LIU/stts.py constants.

Usage:
    python scripts/generate_stts_map.py PATH_TO_UCL_LIU/stts.py

The generated file is self-contained at runtime. Regeneration reads only the
two string constants from stts.py through Python's AST parser.
"""

from __future__ import annotations

import argparse
import ast
from collections import Counter
from pathlib import Path


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_OUTPUT = REPOSITORY_ROOT / "src" / "core" / "data" / "trad2simple.tsv"
SOURCE_NAMES = {"_TC_CDATA", "_TC_TDATA"}
OUTPUT_HEADER = (
    "# Generated mapping data derived from UCL_LIU/stts.py.",
    "# stts.py identifies this map as derived from berniey/hanziconv/charmap.py.",
    "# Modified representation: aligned TDATA/CDATA characters are emitted as TSV pairs.",
    "# Original pair order is preserved so duplicate traditional keys keep first-match semantics.",
)


def load_source_arrays(source_path: Path) -> tuple[str, str]:
    source = source_path.read_text(encoding="utf-8-sig")
    module = ast.parse(source, filename=str(source_path))
    kit = next(
        (
            node
            for node in module.body
            if isinstance(node, ast.ClassDef) and node.name == "kit"
        ),
        None,
    )
    if kit is None:
        raise ValueError("source does not define class kit")

    values: dict[str, str] = {}
    for statement in kit.body:
        if not isinstance(statement, ast.Assign):
            continue
        for target in statement.targets:
            if not isinstance(target, ast.Name) or target.id not in SOURCE_NAMES:
                continue
            if target.id in values:
                raise ValueError(f"source defines {target.id} more than once")
            value = ast.literal_eval(statement.value)
            if not isinstance(value, str):
                raise ValueError(f"{target.id} must be a string literal")
            values[target.id] = value.strip().replace("\n", "")

    missing = SOURCE_NAMES - values.keys()
    if missing:
        raise ValueError(f"source is missing constants: {', '.join(sorted(missing))}")
    if len(values["_TC_TDATA"]) != len(values["_TC_CDATA"]):
        raise ValueError(
            "source arrays differ in length: "
            f"TDATA={len(values['_TC_TDATA'])}, "
            f"CDATA={len(values['_TC_CDATA'])}"
        )
    if any(character in "\t\r" for name in SOURCE_NAMES for character in values[name]):
        raise ValueError("source arrays contain a tab or carriage return")

    return values["_TC_TDATA"], values["_TC_CDATA"]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="path to UCL_LIU/stts.py")
    parser.add_argument(
        "--output",
        type=Path,
        default=DEFAULT_OUTPUT,
        help=f"output TSV path (default: {DEFAULT_OUTPUT})",
    )
    arguments = parser.parse_args()

    traditional, simplified = load_source_arrays(arguments.source)
    arguments.output.parent.mkdir(parents=True, exist_ok=True)
    rows = [f"{source}\t{target}" for source, target in zip(traditional, simplified)]
    output = "\n".join((*OUTPUT_HEADER, *rows)) + "\n"
    with arguments.output.open("w", encoding="utf-8", newline="\n") as output_file:
        output_file.write(output)

    duplicate_count = sum(count > 1 for count in Counter(traditional).values())
    print(
        f"Wrote {len(rows)} aligned pairs to {arguments.output}; "
        f"{duplicate_count} traditional keys repeat (first mapping is retained at runtime)."
    )


if __name__ == "__main__":
    main()
