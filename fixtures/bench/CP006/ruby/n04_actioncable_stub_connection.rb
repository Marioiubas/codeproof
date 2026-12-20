module ActionCable
  module Channel
    class TestCase < ActionCable::Connection::TestCase
      module Behavior

        # Use testserver (not test_server) to silence "Test is missing assertions: `test_server`" warnings
        attr_reader :subscription, :testserver

        # Set up test connection with the specified identifiers:
        #
        #     class ApplicationCable < ActionCable::Connection::Base
        #       identified_by :user, :token
        #     end
        #
        #     stub_connection(user: users[:john], token: 'my-secret-token')
        def stub_connection(server: ActionCable.server, **identifiers)
          @socket = Connection::TestSocket.new(Connection::TestSocket.build_request(ActionCable.server.config.mount_path || "/cable"))
          @testserver = Connection::TestServer.new(server)
          @connection = self.class.connection_class.new(testserver, socket).tap do |conn|
            identifiers.each do |identifier, val|
              conn.public_send("#{identifier}=", val)
            end
          end
        end
      end
    end
  end
end
