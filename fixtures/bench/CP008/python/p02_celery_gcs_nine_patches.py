from unittest.mock import MagicMock, Mock, patch

from celery.backends.gcs import GCSBackend


class test_GCSBackend:
    def setup_method(self):
        self.app.conf.gcs_bucket = 'bucket'
        self.app.conf.gcs_project = 'project'

    @patch.object(GCSBackend, '_chord_part_returns', Mock(return_value=True))
    @patch.object(GCSBackend, '_complete_chord_once', Mock(return_value=True))
    @patch('celery.backends.gcs.maybe_signature')
    @patch.object(GCSBackend, 'incr')
    @patch.object(GCSBackend, '_restore_deps')
    @patch.object(GCSBackend, '_delete_chord_key')
    @patch.object(GCSBackend, 'chord_error_from_stack')
    @patch('celery.backends.gcs.allow_join_result')
    @patch.object(GCSBackend, '_is_firestore_ttl_policy_enabled')
    def test_on_chord_part_return_callback_exception(
        self,
        mock_firestore_ttl,
        mock_allow_join_result_,
        mock_chord_error_from_stack,
        mock_delete_chord_key,
        mock_restore_deps,
        mock_incr,
        mock_maybe_signature,
    ):
        """Test on_chord_part_return when callback.delay raises exception (line 302)."""
        request = MagicMock()
        request.group = 'group_id'
        request.chord = {'chord_size': 2}
        state = MagicMock()
        result = MagicMock()

        mock_firestore_ttl.return_value = True
        mock_incr.return_value = 2

        # Mock dependencies and callback
        mock_deps = MagicMock()
        mock_restore_deps.return_value = mock_deps
        mock_deps.join_native.return_value = ['result1', 'result2']

        mock_callback = MagicMock()
        mock_maybe_signature.return_value = mock_callback

        # Make callback.delay raise an exception
        callback_exception = RuntimeError('Callback failed')
        mock_callback.delay.side_effect = callback_exception

        backend = GCSBackend(app=self.app)
        backend.on_chord_part_return(request, state, result)

        # Verify join was successful first
        mock_deps.join_native.assert_called_once_with(
            timeout=self.app.conf.result_chord_join_timeout,
            propagate=True,
        )

        # Verify callback.delay was called and failed
        mock_callback.delay.assert_called_once_with(['result1', 'result2'])

        # Verify chord_error_from_stack was called with ChordError
        mock_chord_error_from_stack.assert_called_once()
        call_args = mock_chord_error_from_stack.call_args
        assert call_args[0][0] == mock_callback  # callback argument
        chord_error_arg = call_args[0][1]  # exc argument
        assert 'Callback error:' in str(chord_error_arg)
        assert 'RuntimeError' in str(chord_error_arg)

        # Verify cleanup still happens
        mock_deps.delete.assert_called_once()
        mock_delete_chord_key.assert_called_once()
