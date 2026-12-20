# frozen_string_literal: true

require "active_support/core_ext/erb/util"

module Rails
  # This module helps build the runtime properties that are displayed in
  # Rails::InfoController responses. These include the active \Rails version,
  # Ruby version, Rack version, and so on.
  module Info
    mattr_accessor :properties, default: []

    class << @@properties
      def names
        map(&:first)
      end

      def value_for(property_name)
        if property = assoc(property_name)
          property.last
        end
      end
    end

    class << self # :nodoc:
      def property(name, value = nil)
        value ||= yield
        properties << [name, value] if value
      rescue Exception
      end
    end
  end
end
