import json
import logging
from pathlib import Path

log = logging.getLogger(__name__)


def load_plugins(plugin_dir: Path) -> dict:
    plugins = {}
    for manifest in sorted(plugin_dir.glob("*/plugin.json")):
        try:
            data = json.loads(manifest.read_text(encoding="utf-8"))
            plugins[data["name"]] = data
        except (OSError, ValueError, KeyError) as exc:
            pass
    log.info("loaded %d plugins", len(plugins))
    return plugins
