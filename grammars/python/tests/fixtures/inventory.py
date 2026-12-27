"""Stock levels for a small shop."""

from __future__ import annotations

import csv
import re
from collections import defaultdict
from dataclasses import dataclass, field
from pathlib import Path
from typing import TYPE_CHECKING, Any, ClassVar, Generic, TypeVar

if TYPE_CHECKING:
    from collections.abc import Iterable, Iterator

T = TypeVar("T", bound="Item")
_SKU = re.compile(r"^(?P<group>[A-Z]{2,4})-(\d+)$")
DEFAULTS: dict[str, int | float] = {
    "reorder_at": 5,
    "discount": 0.15,
    "limit": 10_000,
}


class StockError(ValueError):
    """Raised when an item cannot be sold."""


@dataclass(frozen=True, slots=True)
class Item:
    sku: str
    price: float
    count: int = 0
    tags: list[str] = field(default_factory=list)
    currency: ClassVar[str] = "EUR"

    def __post_init__(self) -> None:
        if not _SKU.match(self.sku) or self.price < 0:
            raise ValueError(f"bad item {self.sku!r}: {self.price:.2f}")

    @property
    def value(self) -> float:
        return self.price * self.count

    @classmethod
    def from_row(cls: type[T], row: dict[str, str], /, *, strict: bool = True) -> T:
        try:
            price = float(row["price"])
        except (KeyError, ValueError) as error:
            if strict:
                raise StockError(f"row {row}") from error
            price = 0.0
        else:
            price = round(price, 2)
        return cls(row["sku"], price, int(row.get("count") or 0))


class Inventory(Generic[T]):
    def __init__(self, items: Iterable[T] = (), **options: Any):
        self._items = {item.sku: item for item in items}
        self.options = {**DEFAULTS, **options}

    def __iter__(self) -> Iterator[T]:
        yield from self._items.values()

    def total(self) -> float:
        total = 0
        for item in self:
            total += item.price * item.count - item.price * self.options["discount"]
        return total

    def by_group(self):
        groups = defaultdict(list)
        for sku, item in sorted(self._items.items(), key=lambda pair: pair[1].value):
            groups[sku.split("-", 1)[0]].append(item)
        return dict(groups)

    def low(self, at=None):
        limit = at if at is not None else self.options["reorder_at"]
        return [i for i in self if i.count <= limit and "seasonal" not in i.tags]


def load(path: str | Path, *, encoding="utf-8") -> Inventory[Item]:
    with open(path, newline="", encoding=encoding) as source:
        rows = csv.DictReader(source)
        return Inventory(Item.from_row(row, strict=False) for row in rows if row)


def report(stock, width=20):
    lines = [
        f"{item.sku:<{width}}{item.count:>6} {item.currency}"
        for item in stock
        if item.count
    ]
    lines[1:1] = ["-" * (width + 6)]
    return "\n".join(lines), len(lines) - 1


if __name__ == "__main__":
    import sys

    text, count = report(load(sys.argv[1]))
    print(text, f"{count} item{'s' if count != 1 else ''}", sep="\n\n", file=sys.stderr)
