"""Every `$ nq ...` example in nq/README.md gives the output shown under it."""

import os
import re
import shlex
import textwrap
from pathlib import Path

import pytest

from nql.cli.nq import main

_NQ_DIR = Path(__file__).resolve().parents[3] / "nq"


def _examples() -> list[tuple[str, str]]:
    """The README's examples: each command, without `$ `, and its output."""
    readme = (_NQ_DIR / "README.md").read_text()
    examples: list[tuple[str, str]] = []
    for block in re.findall(r"```console\n(.*?)```", readme, flags=re.DOTALL):
        command: str | None = None
        output: list[str] = []
        # A block inside a list item is indented.
        for line in textwrap.dedent(block).splitlines():
            if line.startswith("$ "):
                if command is not None:
                    examples.append((command, "\n".join(output)))
                command, output = line[2:], []
            else:
                output.append(line)
        if command is not None:
            examples.append((command, "\n".join(output)))
    return examples


@pytest.mark.parametrize(("command", "expected"), _examples())
def test_readme_example(
    command: str, expected: str, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.chdir(_NQ_DIR)
    argv = shlex.split(command)
    assert argv[0] == "nq"
    main(argv[1:])
    captured = capsys.readouterr()
    output = captured.out + captured.err
    assert output.rstrip("\n") == expected.rstrip("\n")


def test_readme_has_examples() -> None:
    assert len(_examples()) > 20
    assert os.path.isdir(_NQ_DIR / "examples")
