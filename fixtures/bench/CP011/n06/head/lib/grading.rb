module Grading
  def self.letter(score)
    raise ArgumentError, 'score out of range' unless (0..100).cover?(score)

    if score >= 90
      'A'
    elsif score >= 80
      'B'
    elsif score >= 70
      'C'
    elsif score >= 60
      'D'
    else
      'F'
    end
  end
end
