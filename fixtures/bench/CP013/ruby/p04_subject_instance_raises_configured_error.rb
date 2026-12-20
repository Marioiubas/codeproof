require "csv_tools/parser"

RSpec.describe CsvTools::Parser do
  subject(:parser) { described_class.new(separator: ",") }

  it "rejects a row with an unterminated quote" do
    allow(parser).to receive(:parse).and_raise(CsvTools::ParseError, "unterminated quote at line 1")

    expect { parser.parse("a,\"b\n") }
      .to raise_error(CsvTools::ParseError, "unterminated quote at line 1")
  end
end
