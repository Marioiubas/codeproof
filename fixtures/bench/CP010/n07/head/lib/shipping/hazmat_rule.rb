module Shipping
  Item = Struct.new(:sku, :hazardous)

  class HazmatRule
    AIR_MODES = %i[air express_air].freeze

    def allowed?(item, mode)
      return true unless item.hazardous
      !AIR_MODES.include?(mode)
    end
  end
end
