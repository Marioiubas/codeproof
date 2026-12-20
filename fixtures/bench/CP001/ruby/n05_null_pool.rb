module ActiveRecord
  module ConnectionAdapters
    class NullPool # :nodoc:
      class NullConfig
        def method_missing(...)
          nil
        end
      end
      NULL_CONFIG = NullConfig.new

      def initialize
        super()
        @monitor = Monitor.new
        @server_version = nil
      end

      def server_version(connection) # :nodoc:
        @server_version || @monitor.synchronize { @server_version ||= connection.get_database_version }
      end

      def schema_reflection
        SchemaReflection.new(nil)
      end

      def schema_cache; end
      def query_cache; end
      def connection_descriptor; end
      def checkin(_); end
      def remove(_); end
      def async_executor; end

      def db_config
        NULL_CONFIG
      end

      def dirties_query_cache
        true
      end

      def pool_transaction_isolation_level; end
      def pool_transaction_isolation_level=(isolation_level)
        raise NotImplementedError, "This method should never be called"
      end
    end
  end
end
