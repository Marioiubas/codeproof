require_relative '../lib/grading'

RSpec.describe Grading do
  # @req(GRADE-01)
  it 'maps each band to its letter' do
    expect(Grading.letter(95)).to eq('A')
    expect(Grading.letter(85)).to eq('B')
    expect(Grading.letter(75)).to eq('C')
    expect(Grading.letter(65)).to eq('D')
    expect(Grading.letter(12)).to eq('F')
  end

  # @req(GRADE-01)
  it 'rejects scores outside 0..100' do
    expect { Grading.letter(101) }.to raise_error(ArgumentError, /out of range/)
  end
end
