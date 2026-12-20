import hashlib
from unittest import TestCase
from unittest.mock import Mock, patch, call, MagicMock

import OpenSSL.SSL
import requests

from samcli.commands.pipeline.bootstrap.guided_context import GITHUB_ACTIONS
from samcli.lib.pipeline.bootstrap.stage import Stage, _get_secure_ssl_context

ANY_STAGE_CONFIGURATION_NAME = "ANY_STAGE_CONFIGURATION_NAME"


class TestStage(TestCase):
    @patch("samcli.lib.pipeline.bootstrap.stage.click")
    @patch("samcli.lib.pipeline.bootstrap.stage.update_stack")
    @patch.object(Stage, "did_user_provide_all_required_resources")
    def test_bootstrap_will_not_deploy_the_cfn_template_if_all_resources_are_already_provided(
        self, did_user_provide_all_required_resources_mock, update_stack_mock, click_mock
    ):
        did_user_provide_all_required_resources_mock.return_value = True
        stage: Stage = Stage(name=ANY_STAGE_CONFIGURATION_NAME)
        stage.bootstrap(confirm_changeset=False)
        update_stack_mock.assert_not_called()

