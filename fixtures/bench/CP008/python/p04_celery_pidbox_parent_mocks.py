from unittest.mock import Mock

from celery.worker.pidbox import Pidbox


class test_Pidbox:

    def test_reset_cancels_old_consumer(self):
        parent = Mock()
        parent.hostname = 'worker@example.com'
        parent.controller = Mock(use_eventloop=False)
        parent.app = Mock()
        parent.app.control.mailbox.Node = Mock()
        node = Mock()
        parent.app.control.mailbox.Node.return_value = node
        parent.connection = Mock()
        parent.connection.channel.side_effect = [Mock(), Mock()]
        parent.connection_errors = ()
        parent.channel_errors = ()
        parent.on_decode_error = Mock()

        pbox = Pidbox(parent)
        old_consumer = Mock()
        new_consumer = Mock()
        node.listen.side_effect = [old_consumer, new_consumer]

        pbox.start(parent)
        pbox.reset()

        old_consumer.cancel.assert_called_once()
        new_consumer.cancel.assert_not_called()
        assert pbox.consumer is new_consumer
