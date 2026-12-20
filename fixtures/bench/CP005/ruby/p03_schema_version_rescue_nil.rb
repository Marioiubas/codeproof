module ActiveRecord
  class SchemaDumper
    private
      attr_accessor :table_name

      def initialize(connection, options = {})
        @connection = connection
        @version = connection.pool.migration_context.current_version rescue nil
        @options = options
        @ignore_tables = [
          add_prefix_and_suffix(ActiveRecord::Base.schema_migrations_table_name),
          add_prefix_and_suffix(ActiveRecord::Base.internal_metadata_table_name),
          Array(ActiveRecord.schema_ignored_tables)
        ].flatten
        @dump_schema_migrations = connection.pool.db_config.dump_schema_migrations?
      end

      # turns 20170404131909 into "2017_04_04_131909"
      def formatted_version
        stringified = @version.to_s
        return stringified unless stringified.length == 14
        stringified.insert(4, "_").insert(7, "_").insert(10, "_")
      end

      def define_arglist
        @dump_schema_migrations || @version.nil? ? "" : "(version: #{formatted_version})"
      end
  end
end
