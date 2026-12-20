from unittest import TestCase
from unittest.mock import patch, call
from samcli.cli.root.command_list import SAM_CLI_COMMANDS
from samcli.cli.formatters import (
    RowDefinition,
    RootCommandHelpTextFormatter,
)
from samcli.cli.row_modifiers import HighlightNewRowNameModifier


class TestRootCommandHelpTextFormatter(TestCase):
    def setUp(self):
        self.formatter = RootCommandHelpTextFormatter()

    def test_write_usage(self):
        prog = "sam"
        args = "validate"
        prefix = "usage: "
        # Expected: blank line, then bold+underlined prefix with bold prog name
        expected_output = [
            call("\n"),  # Blank line before usage
            call(f"\x1b[1m\x1b[4m{prefix}\x1b[0m\x1b[1m{prog}\x1b[0m {args}"),
            call("\n"),
        ]
        with patch.object(self.formatter, "write") as mock_write:
            self.formatter.write_usage(prog, args, prefix)
            self.assertEqual(mock_write.call_args_list, expected_output)
