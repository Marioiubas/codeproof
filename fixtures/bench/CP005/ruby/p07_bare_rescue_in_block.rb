require "csv"

module Imports
  class ContactsImporter
    def initialize(path)
      @path = path
    end

    def run
      imported = 0
      CSV.foreach(@path, headers: true) do |row|
        begin
          Contact.create!(name: row["name"], email: row["email"])
          imported += 1
        rescue
        end
      end
      imported
    end
  end
end
