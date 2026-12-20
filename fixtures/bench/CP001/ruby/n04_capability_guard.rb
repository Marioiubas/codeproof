module ActiveRecord
  module ConnectionAdapters
    class AbstractMysqlAdapter < AbstractAdapter
      def enable_index(table_name, index_name) # :nodoc:
        raise NotImplementedError unless supports_disabling_indexes?

        query = <<~SQL
          ALTER TABLE #{quote_table_name(table_name)} ALTER INDEX #{quote_column_name(index_name)} #{mariadb? ? "NOT IGNORED" : "VISIBLE"}
        SQL
        execute(query)
      end

      def disable_index(table_name, index_name) # :nodoc:
        raise NotImplementedError unless supports_disabling_indexes?

        query = <<~SQL
          ALTER TABLE #{quote_table_name(table_name)} ALTER INDEX #{quote_column_name(index_name)} #{mariadb? ? "IGNORED" : "INVISIBLE"}
        SQL
        execute(query)
      end
    end
  end
end
