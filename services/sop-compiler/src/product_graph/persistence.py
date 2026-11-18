"""SQLite JSON persistence for ProductGraph and OperationSlice cache."""
from __future__ import annotations

from pathlib import Path
import sqlite3

from .models import OperationSlice, ProductGraph


class ProductGraphStore:
    def __init__(self, db_path: str | Path) -> None:
        self.db_path = Path(db_path)
        self.db_path.parent.mkdir(parents=True, exist_ok=True)
        self._init_schema()

    def _connect(self) -> sqlite3.Connection:
        conn = sqlite3.connect(str(self.db_path))
        conn.row_factory = sqlite3.Row
        return conn

    def _init_schema(self) -> None:
        with self._connect() as conn:
            conn.executescript(
                """
                CREATE TABLE IF NOT EXISTS product_graphs (
                    job_id TEXT PRIMARY KEY,
                    product_code TEXT NOT NULL,
                    bom_version TEXT NOT NULL,
                    graph_json TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS operation_slices (
                    slice_sha256 TEXT PRIMARY KEY,
                    job_id TEXT NOT NULL,
                    op_code TEXT NOT NULL,
                    slice_json TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_slices_job ON operation_slices(job_id, op_code);
                """
            )

    def save_graph(self, job_id: str, graph: ProductGraph) -> None:
        with self._connect() as conn:
            conn.execute(
                """
                INSERT OR REPLACE INTO product_graphs (job_id, product_code, bom_version, graph_json)
                VALUES (?, ?, ?, ?)
                """,
                (job_id, graph.product_code, graph.bom_version, graph.model_dump_json()),
            )
            for op in graph.operations:
                conn.execute(
                    """
                    INSERT OR REPLACE INTO operation_slices (slice_sha256, job_id, op_code, slice_json)
                    VALUES (?, ?, ?, ?)
                    """,
                    (op.slice_sha256, job_id, op.op_code, op.model_dump_json()),
                )

    def load_graph(self, job_id: str) -> ProductGraph | None:
        with self._connect() as conn:
            row = conn.execute(
                "SELECT graph_json FROM product_graphs WHERE job_id = ?",
                (job_id,),
            ).fetchone()
            if row is None:
                return None
            return ProductGraph.model_validate_json(row["graph_json"])

    def get_slice_by_hash(self, slice_sha256: str) -> OperationSlice | None:
        with self._connect() as conn:
            row = conn.execute(
                "SELECT slice_json FROM operation_slices WHERE slice_sha256 = ?",
                (slice_sha256,),
            ).fetchone()
            if row is None:
                return None
            return OperationSlice.model_validate_json(row["slice_json"])
