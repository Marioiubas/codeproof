from pathlib import Path
from unittest import TestCase
from unittest.mock import MagicMock, patch, call
from samcli.lib.providers.provider import ResourceIdentifier
from samcli.lib.sync.infra_sync_executor import datetime, InfraSyncExecutor
from botocore.exceptions import ClientError
from parameterized import parameterized
from samcli.lib.telemetry.event import Event, EventTracker


class TestInfraSyncExecutor(TestCase):
    def setUp(self):
        self.build_context = MagicMock()
        self.package_context = MagicMock()
        self.deploy_context = MagicMock()
        self.sync_context = MagicMock()
        EventTracker.clear_trackers()

    @parameterized.expand([(True,), (False,)])
    @patch("samcli.lib.sync.infra_sync_executor.InfraSyncExecutor._auto_skip_infra_sync")
    @patch("samcli.lib.sync.infra_sync_executor.Session")
    @patch("samcli.lib.sync.infra_sync_executor.datetime")
    def test_execute_infra_sync(self, auto_skip_infra_sync, datetime_mock, session_mock, auto_skip_infra_sync_mock):
        datetime_mock.now.return_value = datetime(2023, 2, 8, 12, 12, 12)
        last_infra_sync_time = datetime(2023, 2, 4, 12, 12, 12)
        self.sync_context.skip_deploy_sync = True
        self.sync_context.get_latest_infra_sync_time.return_value = last_infra_sync_time
        infra_sync_executor = InfraSyncExecutor(
            self.build_context, self.package_context, self.deploy_context, self.sync_context
        )
        auto_skip_infra_sync_mock.return_value = auto_skip_infra_sync

        infra_sync_result = infra_sync_executor.execute_infra_sync(True)

        executed = infra_sync_result.infra_sync_executed
        code_sync_resources = infra_sync_result.code_sync_resources

        self.build_context.set_up.assert_called_once()
        self.build_context.run.assert_called_once()
        self.package_context.run.assert_called_once()

        if not auto_skip_infra_sync:
            self.deploy_context.run.assert_called_once()
            self.sync_context.update_infra_sync_time.assert_called_once()
            self.assertEqual(code_sync_resources, set())
            self.assertEqual(len(EventTracker.get_tracked_events()), 3)
            self.assertIn(Event("SyncFlowStart", "SkipInfraSyncExecute"), EventTracker.get_tracked_events())
            self.assertIn(Event("SyncFlowStart", "InfraSyncExecute"), EventTracker.get_tracked_events())
            self.assertIn(Event("SyncFlowEnd", "InfraSyncExecute"), EventTracker.get_tracked_events())
        else:
            self.assertEqual(len(EventTracker.get_tracked_events()), 2)
            self.assertIn(Event("SyncFlowStart", "SkipInfraSyncExecute"), EventTracker.get_tracked_events())
            self.assertIn(Event("SyncFlowEnd", "SkipInfraSyncExecute"), EventTracker.get_tracked_events())

        self.assertEqual(executed, not auto_skip_infra_sync)
