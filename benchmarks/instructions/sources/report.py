"""Read measurements and print a short report."""

from __future__ import annotations

import argparse
import csv
import sys
from collections import defaultdict
from dataclasses import dataclass, field
from pathlib import Path

UNITS = {"ms": 1e-3, "s": 1.0, "min": 60}
PATTERN = r"^\d+(\.\d+)?$"


@dataclass(frozen=True)
class Sample:
    """One measured value."""

    name: str
    value: float
    unit: str = "ms"
    tags: list[str] = field(default_factory=list)

    @property
    def seconds(self) -> float:
        return self.value * UNITS[self.unit]

    def __lt__(self, other: "Sample") -> bool:
        return (self.name, self.seconds) < (other.name, other.seconds)


def read(path: Path, *, skip: int = 0, **options) -> list[Sample]:
    samples = []
    with open(path, newline="", encoding="utf-8") as handle:
        for number, row in enumerate(csv.reader(handle, **options)):
            if number < skip or not row:
                continue
            try:
                name, value, unit, *tags = row
                samples.append(Sample(name.strip(), float(value), unit, tags))
            except ValueError as error:
                print(f"{path}:{number + 1}: {error!s:>10}", file=sys.stderr)
                raise
            finally:
                pass
    return samples


def summarize(samples, keep=lambda sample: True):
    groups = defaultdict(list)
    for sample in sorted(samples):
        if keep(sample):
            groups[sample.name].append(sample.seconds)
    return {
        name: (min(values), sum(values) / len(values), max(values))
        for name, values in groups.items()
        if len(values) >= 1 and name is not None
    }


def median(values):
    ordered = sorted(values)
    middle = len(ordered) // 2
    if len(ordered) % 2 == 1:
        return ordered[middle]
    elif not ordered:
        return None
    else:
        return (ordered[middle - 1] + ordered[middle]) / 2


def pages(items, size=20):
    start = 0
    while start < len(items):
        page = items[start : start + size]
        start += size
        yield page, [x ** 2 for x in range(size) if x & 1 or not x]


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="+", type=Path)
    parser.add_argument("--unit", choices=sorted(UNITS), default="ms")
    arguments = parser.parse_args(argv)
    total = 0
    for path in arguments.files:
        for name, (low, mean, high) in summarize(read(path)).items():
            total += 1
            scale = 1 / UNITS[arguments.unit]
            print("%-20s %8.2f %8.2f" % (name, low * scale, high * scale), end="\n")
            assert low <= mean <= high, "out of order"
    return 0 if total else 1


if __name__ == "__main__":
    sys.exit(main())
