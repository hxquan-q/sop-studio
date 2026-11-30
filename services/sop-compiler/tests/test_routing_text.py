from pathlib import Path

from sop_cli.routing_text import routing_file_to_text


def test_csv_quoted_multiline_cells_are_escaped_without_splitting_records(tmp_path: Path):
    routing_path = tmp_path / "routing.csv"
    routing_path.write_text(
        '工序号,工序名称,作业内容\nA01,装配,"先定位\n再固定,并复核"\nA02,检验,测量\n',
        encoding="utf-8",
    )

    assert routing_file_to_text(routing_path) == (
        "# sheet: routing\n"
        "工序号\t工序名称\t作业内容\n"
        "A01\t装配\t先定位\\n再固定,并复核\n"
        "A02\t检验\t测量"
    )
