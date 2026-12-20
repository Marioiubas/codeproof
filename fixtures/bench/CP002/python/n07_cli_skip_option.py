from click.testing import CliRunner

from devtool.cli import main


def test_skip_option_omits_named_step():
    runner = CliRunner()
    result = runner.invoke(main, ["build", "--skip", "lint", "--skip", "typecheck"])
    assert result.exit_code == 0
    assert "lint: skipped" in result.output
    assert "typecheck: skipped" in result.output
    assert "compile: ok" in result.output


def test_unknown_skip_target_fails():
    result = CliRunner().invoke(main, ["build", "--skip", "nope"])
    assert result.exit_code == 2
    assert "Invalid value for '--skip'" in result.output
