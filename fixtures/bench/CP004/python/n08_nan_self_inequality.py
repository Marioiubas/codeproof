from stats import mean


def test_mean_of_empty_is_nan():
    result = mean([])
    # NaN is the only value that is not equal to itself
    assert result != result
