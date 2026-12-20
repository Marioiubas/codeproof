import pytest

from service.config import load_config


def test_load_config_reads_overrides_from_environment(monkeypatch):
    monkeypatch.setenv("SERVICE_PORT", "9090")
    monkeypatch.setenv("SERVICE_DEBUG", "true")
    monkeypatch.setenv("SERVICE_ALLOWED_HOSTS", "a.example,b.example")
    monkeypatch.delenv("SERVICE_LOG_LEVEL", raising=False)

    config = load_config()

    assert config.port == 9090
    assert config.debug is True
    assert config.allowed_hosts == ["a.example", "b.example"]
    assert config.log_level == "INFO"


def test_load_config_rejects_bad_port(monkeypatch):
    monkeypatch.setenv("SERVICE_PORT", "not-a-number")

    with pytest.raises(ValueError, match="SERVICE_PORT"):
        load_config()
