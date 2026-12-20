from mytool.cli import main


def test_version_flag_prints_version(capsys):
    exit_code = main(["--version"])

    out = capsys.readouterr().out
    assert out == "mytool 1.2.0\n"
    assert exit_code == 0
