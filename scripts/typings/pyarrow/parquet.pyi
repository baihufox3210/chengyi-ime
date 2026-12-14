from collections.abc import Iterator

class Schema:
    names: list[str]

class Array:
    def to_pylist(self) -> list[str]: ...

class RecordBatch:
    def column(self, name: str) -> Array: ...

class ParquetFile:
    schema_arrow: Schema
    def __init__(self, source: str) -> None: ...
    def iter_batches(
        self, batch_size: int, columns: list[str]
    ) -> Iterator[RecordBatch]: ...
