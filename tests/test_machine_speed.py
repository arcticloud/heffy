"""tests/machine_speed.py: a cap in milliseconds goes up only on a slower machine, and by no more than it is slower."""

import machine_speed


def test_a_cap_grows_by_as_much_as_the_machine_is_slower(monkeypatch):
    monkeypatch.setattr(machine_speed, "slower", lambda: 1.5)
    assert not machine_speed.over(9.0, 10.0)
    assert not machine_speed.over(14.0, 10.0)
    assert machine_speed.over(16.0, 10.0)


def test_a_faster_machine_keeps_the_cap():
    assert machine_speed.slower() >= 1.0
    assert not machine_speed.over(10.0, 10.0)
