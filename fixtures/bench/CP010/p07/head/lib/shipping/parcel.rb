module Shipping
  Item = Struct.new(:sku, :weight_g, :hazardous)

  class Parcel
    attr_reader :items

    def initialize
      @items = []
    end

    def <<(item)
      @items << item
      self
    end

    def weight_g
      @items.sum(&:weight_g)
    end
  end
end
