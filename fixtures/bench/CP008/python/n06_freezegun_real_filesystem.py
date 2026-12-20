from freezegun import freeze_time

from backups.rotate import rotate_backups


@freeze_time("2024-03-10 12:00:00")
def test_rotate_keeps_last_seven_daily_backups(tmp_path):
    for day in range(1, 11):
        (tmp_path / f"db-2024-03-{day:02d}.sql.gz").write_bytes(b"x")

    removed = rotate_backups(tmp_path, keep_days=7)

    assert sorted(p.name for p in removed) == [
        "db-2024-03-01.sql.gz",
        "db-2024-03-02.sql.gz",
        "db-2024-03-03.sql.gz",
    ]
    assert len(list(tmp_path.iterdir())) == 7
