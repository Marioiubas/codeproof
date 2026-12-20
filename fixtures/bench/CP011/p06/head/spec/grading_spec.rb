require_relative '../lib/grading'

RSpec.describe Grading do
  # @req(GRADE-01)
  it 'maps each band to its letter' do
    expect(Grading.letter(95)).to eq('A')
    expect(Grading.letter(85)).to eq('B')
    expect(Grading.letter(75)).to eq('C')
    expect(Grading.letter(65)).to eq('D')
  end
end
