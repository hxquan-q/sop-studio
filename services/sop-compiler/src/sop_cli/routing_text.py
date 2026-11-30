"""Read-only flattening of routing files (xlsx/xls/csv/txt) into text the parsing agent reads."""
from __future__ import annotations

import csv
import io
from pathlib import Path

import openpyxl
import xlrd


def _cell_text(value: object) -> str:
    if value is None:
        return ""
    if isinstance(value, float) and value.is_integer():
        value = int(value)
    return str(value).strip().replace("\r\n", "\n").replace("\n", "\\n").replace("\t", " ")


def _rows_to_text(sheet_name: str, rows: list[list[object]]) -> str:
    lines = [f"# sheet: {sheet_name}"]
    for row in rows:
        cells = [_cell_text(v) for v in row]
        while cells and not cells[-1]:
            cells.pop()
        if cells:
            lines.append("\t".join(cells))
    return "\n".join(lines)


def _decode_text(path: Path, raw: bytes) -> str:
    for encoding in ("utf-8-sig", "gb18030"):
        try:
            return raw.decode(encoding)
        except UnicodeDecodeError:
            continue
    raise ValueError(f"{path.name}: text is neither UTF-8 nor GB18030")


def routing_file_to_text(path: Path) -> str:
    suffix = path.suffix.lower()
    if suffix in (".xlsx", ".xlsm"):
        wb = openpyxl.load_workbook(path, read_only=True, data_only=True)
        try:
            blocks = [_rows_to_text(ws.title, [list(r) for r in ws.iter_rows(values_only=True)]) for ws in wb.worksheets]
        finally:
            wb.close()
        return "\n\n".join(blocks)
    if suffix == ".xls":
        book = xlrd.open_workbook(str(path))
        return "\n\n".join(
            _rows_to_text(sh.name, [sh.row_values(r) for r in range(sh.nrows)]) for sh in book.sheets()
        )
    if suffix in (".csv", ".tsv"):
        decoded = _decode_text(path, path.read_bytes())
        delimiter = "\t" if suffix == ".tsv" else ","
        rows = [list(row) for row in csv.reader(io.StringIO(decoded, newline=""), delimiter=delimiter)]
        return _rows_to_text(path.stem, rows)
    if suffix in (".txt", ".md"):
        return f"# sheet: {path.stem}\n" + _decode_text(path, path.read_bytes())
    raise ValueError(f"Unsupported routing file type '{suffix}' (use .xlsx/.xls/.csv/.txt)")
