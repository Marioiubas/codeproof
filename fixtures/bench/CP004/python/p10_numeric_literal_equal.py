import math

from geometry import Circle


def test_area_of_unit_circle():
    c = Circle(radius=1)
    assert math.isclose(c.area(), math.pi)
    assert 1 == 1.0
